//! Finite real-Turso capture qualification. No unit cases or user workspace data.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::{DocumentKey, StorageError},
    domain::{
        CaptureId, WorkspaceId,
        response_capture::{CaptureMetadata, CaptureSource, MAX_BODY_BYTES, ResponseCapture},
    },
    records::{
        RecordMutation, RecordPage, RecordQuery, RecordRevision, RecordStore, RecordStoreHandle,
        StoredRecord,
    },
    response_captures::{
        MAX_CAPTURES, ResponseCaptureRepository, comparison_baseline, decode_capture_file,
        encode_capture_file,
    },
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

struct LoseAcknowledgement {
    records: RecordStoreHandle,
    once: AtomicBool,
}
#[async_trait::async_trait]
impl RecordStore for LoseAcknowledgement {
    async fn list(&self, query: &RecordQuery) -> Result<RecordPage, StorageError> {
        self.records.list(query).await
    }
    async fn read(&self, keys: &[DocumentKey]) -> Result<Vec<Option<StoredRecord>>, StorageError> {
        self.records.read(keys).await
    }
    async fn commit(
        &self,
        changes: &[RecordMutation],
    ) -> Result<Vec<RecordRevision>, StorageError> {
        let result = self.records.commit(changes).await?;
        if self.once.swap(false, Ordering::SeqCst) {
            return Err(StorageError::Protocol(
                "Acceptance: acknowledgement lost after real commit".into(),
            ));
        }
        Ok(result)
    }
}

fn capture(workspace: WorkspaceId, body: Vec<u8>, source: CaptureSource) -> ResponseCapture {
    ResponseCapture {
        metadata: CaptureMetadata {
            id: CaptureId::new(),
            workspace,
            name: "Repeated capture name".into(),
            captured_at_ms: 1_792_000_000_000,
            source,
            status: 200,
            headers: vec![
                ("X-Duplicate".into(), "one".into()),
                ("X-Duplicate".into(), "two".into()),
                ("Set-Cookie".into(), "private-fixture=1".into()),
            ],
        },
        body,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("response-captures-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let db = root.join("workspace.db");
    let storage = TursoStorageClient::create_new(&worker, &db, StorageLimits::default()).await?;
    let result = async {
        let records: RecordStoreHandle = Arc::new(storage.clone());
        let workspace =
            DesktopWorkspace::create(records.clone(), "Capture acceptance".into()).await?;
        let id = workspace.workspace_id();
        let repo = workspace.response_captures();
        let mut saved = Vec::new();
        for (bytes, source) in [
            (vec![], CaptureSource::HttpRetainedResult),
            (vec![0, 255, 128, 13, 10], CaptureSource::HttpRetainedResult),
            (
                b"{\"data\": {\"hello\": \"world\"}}\r\n".to_vec(),
                CaptureSource::GraphqlRetainedText,
            ),
            (
                vec![b'x'; MAX_BODY_BYTES],
                CaptureSource::HttpRetainedResult,
            ),
        ] {
            let capture = capture(id, bytes, source);
            let index = repo.list().await?;
            repo.save(index.revision, &capture).await?;
            ensure!(repo.get(capture.metadata.id).await? == capture);
            saved.push(capture);
        }
        let index = repo.list().await?;
        ensure!(
            repo.save(index.revision, &saved[0]).await.is_err(),
            "immutable identity"
        );
        ensure!(
            repo.save(
                index.revision,
                &capture(
                    id,
                    vec![0; MAX_BODY_BYTES + 1],
                    CaptureSource::HttpRetainedResult
                )
            )
            .await
            .is_err()
        );
        ensure!(
            repo.save(
                index.revision,
                &capture(id, vec![255], CaptureSource::GraphqlRetainedText)
            )
            .await
            .is_err()
        );
        let foreign = capture(
            WorkspaceId::new(),
            vec![],
            CaptureSource::HttpRetainedResult,
        );
        ensure!(repo.save(index.revision, &foreign).await.is_err());
        let stale = capture(id, b"stale".to_vec(), CaptureSource::HttpRetainedResult);
        ensure!(repo.save(None, &stale).await.is_err());
        ensure!(
            repo.get(stale.metadata.id).await.is_err(),
            "failed transaction has no capture"
        );
        let lossy = ResponseCaptureRepository::new(
            id,
            Arc::new(LoseAcknowledgement {
                records: records.clone(),
                once: AtomicBool::new(true),
            }),
        );
        let uncertain = capture(
            id,
            b"retained once".to_vec(),
            CaptureSource::HttpRetainedResult,
        );
        ensure!(lossy.save(index.revision, &uncertain).await.is_err());
        ensure!(
            repo.get(uncertain.metadata.id).await? == uncertain,
            "explicit reconciliation finds committed data"
        );
        ensure!(repo.list().await?.entries.len() == index.entries.len() + 1);
        saved.push(uncertain);
        for capture in &saved {
            let bytes = encode_capture_file(capture)?;
            let path = root.join(format!("capture-{}.json", capture.metadata.id));
            rustman_infrastructure::export::write_new_export_file_sync(&path, &bytes)
                .map_err(anyhow::Error::msg)?;
            ensure!(decode_capture_file(&std::fs::read(&path)?)? == *capture);
            ensure!(
                rustman_infrastructure::export::write_new_export_file_sync(&path, b"replacement")
                    .is_err()
            );
            ensure!(std::fs::read(&path)? == bytes);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                ensure!(std::fs::metadata(&path)?.permissions().mode() & 0o777 == 0o600);
            }
        }
        let baseline = comparison_baseline(&saved[2], id).map_err(anyhow::Error::msg)?;
        let mut changed = saved[2].clone();
        changed.body = b"{\"data\": {\"hello\": \"changed\"}}\r\n".to_vec();
        let current = comparison_baseline(&changed, id).map_err(anyhow::Error::msg)?;
        ensure!(baseline.compare(&current).contains("changed"));
        let excluded = baseline
            .compare_json(&current, &["/data/hello".into()])
            .map_err(anyhow::Error::msg)?;
        ensure!(
            excluded
                == baseline
                    .compare_json(&baseline, &["/data/hello".into()])
                    .map_err(anyhow::Error::msg)?
        );
        ensure!(baseline.compare(&current) == baseline.compare(&current));
        ensure!(
            repo.get(saved[2].metadata.id).await? == saved[2],
            "comparison does not update saved baseline"
        );
        ensure!(
            comparison_baseline(&saved[1], id).is_err(),
            "binary comparison is rejected"
        );
        ensure!(
            comparison_baseline(&saved[3], id).is_err(),
            "oversized comparison is rejected"
        );
        ensure!(
            comparison_baseline(&saved[2], WorkspaceId::new()).is_err(),
            "foreign baseline is rejected"
        );
        ensure!(decode_capture_file(b"{}").is_err());
        let mut invalid: serde_json::Value =
            serde_json::from_slice(&encode_capture_file(&saved[0])?)?;
        invalid["body_base64"] = serde_json::json!("not base64!");
        ensure!(decode_capture_file(&serde_json::to_vec(&invalid)?).is_err());
        let removed = saved.remove(1);
        ensure!(
            repo.delete(index.revision.unwrap(), removed.metadata.id)
                .await
                .is_err(),
            "stale reviewed deletion rejects concurrent insert"
        );
        ensure!(repo.get(removed.metadata.id).await? == removed);
        let current_index = repo.list().await?;
        let after = repo
            .delete(current_index.revision.unwrap(), removed.metadata.id)
            .await?;
        ensure!(after.entries.len() + 1 == current_index.entries.len());
        ensure!(repo.get(removed.metadata.id).await.is_err());
        ensure!(
            repo.save(after.revision, &removed).await.is_err(),
            "retired identity cannot be reused"
        );
        let lossy_delete = ResponseCaptureRepository::new(
            id,
            Arc::new(LoseAcknowledgement {
                records: records.clone(),
                once: AtomicBool::new(true),
            }),
        );
        let removed = saved.remove(0);
        ensure!(
            lossy_delete
                .delete(after.revision.unwrap(), removed.metadata.id)
                .await
                .is_err()
        );
        ensure!(
            !repo
                .list()
                .await?
                .entries
                .iter()
                .any(|entry| entry.id == removed.metadata.id),
            "lost delete acknowledgement reconciles without replay"
        );
        ensure!(workspace.projection().await?.workspace.requests.is_empty());
        let backup = workspace.capture_backup(Default::default(), None).await?;
        ensure!(
            backup.summary().requests == 0,
            "captures are not silently included as request definitions"
        );

        let count_workspace =
            DesktopWorkspace::create(records.clone(), "Count budget".into()).await?;
        let count_repo = count_workspace.response_captures();
        let mut count_index = count_repo.list().await?;
        for _ in 0..MAX_CAPTURES {
            count_index = count_repo
                .save(
                    count_index.revision,
                    &capture(
                        count_workspace.workspace_id(),
                        vec![],
                        CaptureSource::HttpRetainedResult,
                    ),
                )
                .await?;
        }
        ensure!(
            count_repo
                .save(
                    count_index.revision,
                    &capture(
                        count_workspace.workspace_id(),
                        vec![],
                        CaptureSource::HttpRetainedResult
                    )
                )
                .await
                .is_err()
        );
        ensure!(count_repo.list().await?.entries.len() == MAX_CAPTURES);

        let size_workspace = DesktopWorkspace::create(records, "Byte budget".into()).await?;
        let size_repo = size_workspace.response_captures();
        let mut size_index = size_repo.list().await?;
        let mut rejected = false;
        for _ in 0..32 {
            let capture = capture(
                size_workspace.workspace_id(),
                vec![0xff; MAX_BODY_BYTES],
                CaptureSource::HttpRetainedResult,
            );
            match size_repo.save(size_index.revision, &capture).await {
                Ok(next) => size_index = next,
                Err(StorageError::InvalidInput(_)) => {
                    ensure!(size_repo.get(capture.metadata.id).await.is_err());
                    rejected = true;
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        ensure!(rejected && size_repo.list().await?.entries == size_index.entries);
        Ok::<_, anyhow::Error>((id, saved))
    }
    .await;
    storage.close().await;
    let (id, saved) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &db, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(id, Arc::new(storage.clone())).await?;
        let repo = workspace.response_captures();
        ensure!(repo.list().await?.entries.len() == saved.len());
        for capture in &saved {
            ensure!(repo.get(capture.metadata.id).await? == *capture);
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    std::fs::write(
        root.join("evidence.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "result": "passed", "restart_exact": true, "binary_empty_crlf": true,
            "duplicate_headers": true, "immutable": true, "cross_workspace_rejected": true,
            "stale_rejected": true, "lost_acknowledgement_reconciled_without_replay": true,
            "count_and_byte_budgets": true, "network_execution": false, "native_dialog": "pending",
            "export_exact_private_non_overwriting": true, "read_only_comparison": true,
            "foreign_binary_oversize_comparison_rejected": true, "reviewed_delete_and_lost_ack_reconciliation": true,
        }))?,
    )?;
    println!("Response captures passed: {}", root.display());
    Ok(())
}
