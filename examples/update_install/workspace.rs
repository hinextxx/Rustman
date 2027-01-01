//! Saved and unsaved requests reopened through the packaged storage worker.
use anyhow::{ensure, Context, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, ProtocolDefinition, RequestDefinition},
        RequestId, WorkspaceId,
    },
    installation::NativeInstallationRepository,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::runtime::Builder;

pub(super) struct Workspace {
    id: WorkspaceId,
    requests: Vec<Expected>,
}

struct Expected {
    id: RequestId,
    definition: RequestDefinition,
    saved: bool,
}

async fn request(ws: &mut DesktopWorkspace, name: &str, saved: bool) -> Result<Expected> {
    let definition = RequestDefinition::new(
        name,
        ProtocolDefinition::Http(HttpDefinition {
            url: format!("https://example.invalid/{name}/{}", uuid::Uuid::new_v4()),
            ..Default::default()
        }),
    );
    let id = ws.create_definition(definition.clone()).await?;
    if saved {
        ws.save_request(id, None).await?;
    }
    Ok(Expected {
        id,
        definition,
        saved,
    })
}

impl Workspace {
    pub(super) fn create(worker: &Path, candidate: &Path, dir: &Path) -> Result<Self> {
        Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let db = dir.join("rustman.db");
                let limits = StorageLimits::default();
                let store = TursoStorageClient::create_new(worker, &db, limits).await?;
                let result = async {
                    let id = WorkspaceId::new();
                    let records = Arc::new(store.clone());
                    NativeInstallationRepository::new(records.clone())
                        .create_workspace(id, "Update acceptance".into())
                        .await?;
                    let mut ws = DesktopWorkspace::load(id, records).await?;
                    Ok::<_, anyhow::Error>(Self {
                        id,
                        requests: vec![
                            request(&mut ws, "Saved", true).await?,
                            request(&mut ws, "Draft", false).await?,
                        ],
                    })
                }
                .await;
                store.close().await;
                let mut expected = result?;
                // Reopen the same installation with the candidate worker and
                // make a new write before testing rollback and old-worker reads.
                let current =
                    TursoStorageClient::connect_existing(candidate, &db, StorageLimits::default())
                        .await?;
                let added = async {
                    let mut ws =
                        DesktopWorkspace::load(expected.id, Arc::new(current.clone())).await?;
                    request(&mut ws, "Candidate", true).await
                }
                .await;
                current.close().await;
                expected.requests.push(added?);
                Ok(expected)
            })
    }

    pub(super) fn verify(&self, worker: &Path, dir: &Path) -> Result<()> {
        Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                // After the client exits, its worker observes EOF and releases
                // the exclusive workspace lease. Never open a replacement store.
                let started = std::time::Instant::now();
                let store = loop {
                    match TursoStorageClient::connect_existing(
                        worker,
                        &dir.join("rustman.db"),
                        StorageLimits::default(),
                    )
                    .await
                    {
                        Ok(store) => break store,
                        Err(_) if started.elapsed() < Duration::from_secs(5) => {
                            tokio::time::sleep(Duration::from_millis(200)).await
                        }
                        Err(error) => return Err(error.into()),
                    }
                };
                let result = async {
                    let records = Arc::new(store.clone());
                    let installation = NativeInstallationRepository::new(records.clone())
                        .load()
                        .await?
                        .context("Lost native installation")?;
                    ensure!(installation.value.workspace_id == self.id);
                    let ws = DesktopWorkspace::load(self.id, records).await?;
                    for expected in &self.requests {
                        let request = ws.opened_request(expected.id)?;
                        ensure!(
                            request.definition == expected.definition
                                && request.saved_revision.is_some() == expected.saved
                                && request.is_dirty != expected.saved,
                            "Request contents or save state changed"
                        );
                    }
                    Ok(())
                }
                .await;
                store.close().await;
                result
            })
    }
}
