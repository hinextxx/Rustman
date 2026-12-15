use super::*;
use rustman_application::exchange::{ConflictPolicy, CredentialPolicy, MAX_EXCHANGE_BYTES};
use std::path::PathBuf;

impl NativeGuiController {
    pub(super) async fn prepare_collection_export(
        &mut self, scope: rustman_application::exchange::CollectionExportScope, include_credentials: bool,
    ) -> Result<(), String> {
        self.pending_export = None;
        let policy = if include_credentials { CredentialPolicy::Include } else { CredentialPolicy::Exclude };
        let prepared = self.workspace.prepare_collection_export(scope, policy).await.map_err(storage)?;
        let preview = prepared.preview.clone();
        let preview_id = uuid::Uuid::new_v4();
        self.pending_export = Some((preview_id, prepared));
        self.tx.send(GuiUpdate::CollectionExportPreview { preview_id, preview }).await.map_err(|_| "The GUI is unavailable".into())
    }

    pub(super) async fn write_collection_export(&mut self, preview_id: uuid::Uuid, path: PathBuf) -> Result<(), String> {
        if self.pending_export.as_ref().is_none_or(|(id, _)| *id != preview_id) {
            return Err("Export preview expired; select the saved scope again".into());
        }
        let (_, prepared) = self.pending_export.take().expect("checked export identity");
        super::files::write_export_file(path, prepared.into_content()).await?;
        self.toast("Exported the reviewed saved snapshot").await;
        Ok(())
    }

    pub(super) async fn export_workflow_bundle(
        &mut self,
        id: rustman_application::domain::RunProfileId,
        path: PathBuf,
        include_credentials: bool,
    ) -> Result<(), String> {
        let policy = if include_credentials {
            CredentialPolicy::Include
        } else {
            CredentialPolicy::Exclude
        };
        let content = self
            .workspace
            .export_workflow_bundle(&[id], policy)
            .await
            .map_err(storage)?;
        super::files::write_export_file(path, content).await?;
        self.toast("Exported saved workflow and referenced dependencies")
            .await;
        Ok(())
    }

    pub(super) async fn export_native_collections(
        &mut self,
        path: PathBuf,
        include_credentials: bool,
    ) -> Result<(), String> {
        let policy = if include_credentials {
            CredentialPolicy::Include
        } else {
            CredentialPolicy::Exclude
        };
        let content = self
            .workspace
            .export_collections(policy)
            .await
            .map_err(storage)?;
        super::files::write_export_file(path, content).await?;
        self.toast("Exported saved native collections and environments")
            .await;
        Ok(())
    }

    pub(super) async fn preview_exchange(
        &mut self,
        path: PathBuf,
        as_copies: bool,
        workflow: bool,
    ) -> Result<(), String> {
        self.pending_exchange = None;
        let content = blocking_import(move || read_import_text(&path, MAX_EXCHANGE_BYTES)).await?;
        let policy = if as_copies {
            ConflictPolicy::ImportAsCopies
        } else {
            ConflictPolicy::Reject
        };
        let plan = if workflow {
            self.workspace
                .preview_workflow_import(
                    &content,
                    policy,
                    Some(&rustman_runner_host::grpc_service()),
                )
                .await
                .map_err(storage)?
                .0
        } else {
            self.workspace
                .preview_collection_import(&content, policy)
                .await
                .map_err(storage)?
        };
        let preview = plan.preview.clone();
        let preview_id = uuid::Uuid::new_v4();
        self.pending_exchange = Some((preview_id, plan));
        self.tx
            .send(GuiUpdate::NativeCollectionPreview {
                preview_id,
                preview,
            })
            .await
            .map_err(|_| "The GUI is unavailable".to_string())
    }

    pub(super) async fn apply_native_collections(
        &mut self,
        preview_id: uuid::Uuid,
    ) -> Result<(), String> {
        if self
            .pending_exchange
            .as_ref()
            .is_none_or(|(id, _)| *id != preview_id)
        {
            return Err("Import preview expired; preview the file again".into());
        }
        let (_, plan) = self
            .pending_exchange
            .take()
            .expect("preview identity was checked");
        let receipt = self.workspace.import_collections(plan).await.map_err(|error| {
            format!("{error}. Import preview consumed; reload and inspect the workspace before retrying an uncertain write.")
        })?;
        self.toast(format!(
            "Imported {} profiles, {} collections, {} requests and {} environments atomically",
            receipt.profiles, receipt.collections, receipt.requests, receipt.environments
        ))
        .await;
        Ok(())
    }
}
