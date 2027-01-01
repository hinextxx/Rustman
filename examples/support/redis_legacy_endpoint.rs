//! Recover pre-security saved input without connecting or disclosing inline userinfo.
use anyhow::{ensure, Context, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::DocumentKey,
    domain::{
        history::{HistoryEntry, HistoryOrigin},
        request::{ProtocolDefinition, RedisDefinition, RequestDefinition},
        ExecutionId,
    },
    exchange::CredentialPolicy,
    history::HistoryRepository,
    records::{RecordMutation, RecordStore},
    workspace_backup::{CaptureOptions, WorkspaceCapture},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

// These are deliberately invalid placeholder bytes. No ACL or network peer is involved.
const UNSAFE: &str = "redis://fixture-only:masked-sentinel@127.0.0.1:1/0";
const FIXED: &str = "redis://127.0.0.1:1/0";

fn redis_draft(name: &str) -> RequestDefinition {
    RequestDefinition::new(
        name,
        ProtocolDefinition::Redis(RedisDefinition {
            endpoint: FIXED.into(),
            key: format!("retained-{name}"),
            ..Default::default()
        }),
    )
}

fn masked(request: &RequestDefinition) -> bool {
    matches!(&request.protocol, ProtocolDefinition::Redis(input)
        if input.endpoint_unavailable() && input.key == format!("retained-{}", request.name))
        && request.validate_for_save().is_err()
        && serde_json::to_string(request).is_err()
}

pub(super) async fn qualify(root: &Path) -> Result<()> {
    let worker = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").context("Missing target")?)
        .join("debug/rustman-storaged");
    let temp = tempfile::Builder::new()
        .prefix("legacy-redis-")
        .tempdir_in(root)?;
    let db = temp.path().join("rustman.db");
    let store = TursoStorageClient::create_new(&worker, &db, StorageLimits::default()).await?;
    let fixture = async {
        let records = Arc::new(store.clone());
        let mut ws = DesktopWorkspace::create(records.clone(), "Endpoint repair".into()).await?;
        let workspace = ws.workspace_id();
        let saved = ws.create_definition(redis_draft("saved")).await?;
        ws.save_request(saved, None).await?;
        let unaffected = ws.create_definition(redis_draft("unaffected")).await?;
        ws.save_request(unaffected, None).await?;
        let draft = ws.create_definition(redis_draft("draft")).await?;
        let recovery = ws
            .projection()
            .await?
            .workspace
            .recovery_drafts
            .into_iter()
            .find(|d| d.request_id == draft)
            .context("Expected a recovery draft")?;
        let history = ExecutionId::new();
        HistoryRepository::new(workspace, records)
            .insert(&HistoryEntry {
                id: history,
                workspace_id: workspace,
                created_at_ms: 1,
                starred: false,
                origin: HistoryOrigin::Native,
                request: redis_draft("history"),
                status_text: None,
                duration_text: None,
            })
            .await?;

        // Simulate the pre-security editor through an isolated worker. Only
        // the endpoint text differs from records emitted by current APIs.
        let keys = [
            DocumentKey::new(format!("native-request/{workspace}"), saved.to_string())?,
            DocumentKey::new(
                format!("native-draft/{workspace}"),
                recovery.draft_id.to_string(),
            )?,
            DocumentKey::new(format!("native-history/{workspace}"), history.to_string())?,
        ];
        let mut mutations = Vec::new();
        for (key, record) in keys.iter().zip(store.read(&keys).await?) {
            let record = record.context("Missing fixture record")?;
            let mut document: serde_json::Value =
                serde_json::from_str(record.value.as_deref().context("Retired fixture")?)?;
            let path = if key.namespace().starts_with("native-history/") {
                "/entry/request/protocol/input/endpoint"
            } else {
                "/definition/protocol/input/endpoint"
            };
            let endpoint = document.pointer_mut(path).context("Missing endpoint")?;
            ensure!(endpoint == FIXED);
            *endpoint = UNSAFE.into();
            mutations.push(RecordMutation {
                key: key.clone(),
                expected_revision: Some(record.revision),
                value: Some(serde_json::to_string(&document)?),
            });
        }
        store.commit(&mutations).await?;
        Ok::<_, anyhow::Error>((workspace, saved, draft, unaffected, keys, mutations))
    }
    .await;
    store.close().await;
    let (workspace, saved, draft, unaffected, keys, original) = fixture?;
    let store =
        TursoStorageClient::connect_existing(&worker, &db, StorageLimits::default()).await?;
    let result = async {
        let records = Arc::new(store.clone());
        let mut ws = DesktopWorkspace::load(workspace, records.clone()).await?;
        let projection = ws.projection().await?;
        ensure!(masked(
            &projection
                .workspace
                .history
                .first()
                .context("Lost history")?
                .value
                .request
        ));
        ensure!(ws.opened_request(unaffected)?.definition == redis_draft("unaffected"));
        for id in [saved, draft] {
            ensure!(masked(&ws.opened_request(id)?.definition));
            ensure!(ws.save_request(id, None).await.is_err());
        }
        ensure!(ws
            .export_collections(CredentialPolicy::Include)
            .await
            .is_err());
        ensure!(WorkspaceCapture::capture(
            records.clone(),
            workspace,
            CaptureOptions {
                recovery: true,
                history: true,
                ..Default::default()
            },
            None
        )
        .await
        .is_err());
        for (record, expected) in store.read(&keys).await?.iter().zip(original) {
            ensure!(record.as_ref().context("Lost record")?.value == expected.value);
        }
        for (id, name) in [(saved, "saved"), (draft, "draft")] {
            let opened = ws.opened_request(id)?;
            let mut replacement = opened.definition;
            if let ProtocolDefinition::Redis(input) = &mut replacement.protocol {
                input.endpoint = FIXED.into();
            }
            ws.edit_request(id, opened.edit_revision, replacement)
                .await?;
            ws.save_request(id, None).await?;
            ensure!(ws.opened_request(id)?.definition == redis_draft(name));
        }
        let loaded = DesktopWorkspace::load(workspace, records).await?;
        ensure!(loaded.opened_request(unaffected)?.definition == redis_draft("unaffected"));
        ensure!(loaded.opened_request(saved)?.definition == redis_draft("saved"));
        ensure!(loaded.opened_request(draft)?.definition == redis_draft("draft"));
        ensure!(!loaded
            .export_collections(CredentialPolicy::Include)
            .await?
            .contains("masked-sentinel"));
        Ok::<_, anyhow::Error>(())
    }
    .await;
    store.close().await;
    result?;
    println!(
        "Legacy Redis endpoints stayed masked until explicit repair, with unrelated work intact"
    );
    Ok(())
}
