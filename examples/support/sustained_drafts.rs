//! Alternate saved requests and unsaved drafts across two isolated storage workers.
use super::Samples;
use anyhow::{ensure, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        request::{ProtocolDefinition, RequestDefinition, WebSocketDefinition, WebSocketPayload},
        RequestId, WorkspaceId,
    },
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::{sleep, Instant};

pub(super) struct Draft {
    path: PathBuf,
    id: WorkspaceId,
    tabs: [RequestId; 2],
    expected: [RequestDefinition; 2],
    saved_first: bool,
}

impl Draft {
    pub(super) async fn create(root: &Path, worker: &Path, label: &str) -> Result<Self> {
        let directory = root.join(label);
        fs::create_dir(&directory)?;
        let path = directory.join("workspace.db");
        let storage =
            TursoStorageClient::create_new(worker, &path, StorageLimits::default()).await?;
        let result = async {
            let mut desktop =
                DesktopWorkspace::create(Arc::new(storage.clone()), label.into()).await?;
            let expected = [0, 1].map(|tab| draft(label, tab, 0));
            let tabs = [
                desktop.create_definition(expected[0].clone()).await?,
                desktop.create_definition(expected[1].clone()).await?,
            ];
            Ok::<_, anyhow::Error>(Self {
                path,
                id: desktop.workspace_id(),
                tabs,
                expected,
                saved_first: false,
            })
        }
        .await;
        storage.close().await;
        result
    }

    async fn open(
        &self,
        worker: &Path,
        other: &Self,
    ) -> Result<(TursoStorageClient, DesktopWorkspace)> {
        let storage =
            TursoStorageClient::connect_existing(worker, &self.path, StorageLimits::default())
                .await?;
        let desktop = DesktopWorkspace::load(self.id, Arc::new(storage.clone())).await?;
        for i in 0..2 {
            ensure!(
                matches!(
                    desktop.opened_request(other.tabs[i]),
                    Err(StorageError::NotFound)
                ),
                "Foreign workspace tab"
            );
            let loaded = desktop.opened_request(self.tabs[i])?;
            let saved = i == 0 && self.saved_first;
            ensure!(
                loaded.definition == self.expected[i]
                    && loaded.saved_revision.is_some() == saved
                    && loaded.is_dirty != saved,
                "Unexpected restored request or save state"
            );
        }
        Ok((storage, desktop))
    }
}

fn draft(owner: &str, tab: usize, seq: usize) -> RequestDefinition {
    RequestDefinition::new(
        format!("Request {tab}"),
        ProtocolDefinition::Websocket(WebSocketDefinition {
            payload: WebSocketPayload::Text {
                content: format!("  draft {owner} / {tab} / {seq}\r\n"),
            },
            ..Default::default()
        }),
    )
}

pub(super) async fn edit(
    drafts: &mut [Draft; 2],
    worker: &Path,
    end: Instant,
    epoch: usize,
) -> Result<Value> {
    let mut latency = Samples::default();
    let mut reopened = 0;
    while Instant::now() < end || reopened < 2 {
        let index = reopened % 2;
        let other = 1 - index;
        let (storage, mut desktop) = drafts[index].open(worker, &drafts[other]).await?;
        let active = &mut drafts[index];
        reopened += 1;
        let result = async {
            // Switch workspaces after 30 edits, about 15 seconds at this cadence.
            for slot in 0..30 {
                let tab = slot % 2;
                let key = active.tabs[tab];
                let start = Instant::now();
                desktop.activate_request(key).await?;
                let request = desktop.opened_request(key)?;
                let next = draft(
                    &format!("workspace-{index}-{epoch}"),
                    tab,
                    latency.0.len() + 1,
                );
                desktop
                    .edit_request(key, request.edit_revision, next.clone())
                    .await?;
                // Leave the other tab dirty and check both after reopening.
                if tab == 0 {
                    desktop.save_request(key, None).await?;
                    active.saved_first = true;
                }
                latency.record(start);
                active.expected[tab] = next;
                if Instant::now() >= end {
                    break;
                }
                sleep(Duration::from_millis(500)).await;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        drop(desktop);
        storage.close().await;
        result?;
    }
    for i in 0..2 {
        let (storage, desktop) = drafts[i].open(worker, &drafts[1 - i]).await?;
        drop(desktop);
        storage.close().await;
    }
    Ok(json!({
        "workspace_opens": reopened + 2,
        "activate_edit_persist": latency.report()?,
    }))
}
