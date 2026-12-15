//! Production-Turso deletion transactions with injected acknowledgement failures at the port.
use async_trait::async_trait;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::{DocumentKey, StorageError},
    domain::{
        ExecutionId, WorkspaceId,
        history::{HistoryEntry, HistoryOrigin},
        request::RequestDefinition,
    },
    history::{HistoryDeleteResolution, HistoryDeleteScope, HistoryFilter, HistoryRepository},
    records::{
        RecordMutation, RecordPage, RecordQuery, RecordRevision, RecordStore, StoredRecord,
        SummaryPage, SummaryQuery,
    },
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct FaultBoundary {
    owner: TursoStorageClient,
    next: AtomicU8,
}
#[async_trait]
impl RecordStore for FaultBoundary {
    async fn list(&self, q: &RecordQuery) -> std::result::Result<RecordPage, StorageError> {
        self.owner.list(q).await
    }
    async fn summaries(&self, q: &SummaryQuery) -> std::result::Result<SummaryPage, StorageError> {
        self.owner.summaries(q).await
    }
    async fn read(
        &self,
        keys: &[DocumentKey],
    ) -> std::result::Result<Vec<Option<StoredRecord>>, StorageError> {
        self.owner.read(keys).await
    }
    async fn commit(
        &self,
        mutations: &[RecordMutation],
    ) -> std::result::Result<Vec<RecordRevision>, StorageError> {
        let mode = self.next.swap(0, Ordering::SeqCst);
        if mode == 1 {
            return Err(StorageError::Timeout);
        }
        let result = self.owner.commit(mutations).await?;
        if mode == 2 {
            return Err(StorageError::Timeout);
        }
        Ok(result)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}

async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("missing storage executable")?);
    let root = PathBuf::from(args.next().ok_or("missing artifact root")?).canonicalize()?;
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Invalid isolated artifact arguments".into());
    }
    let directory = root.join(format!("history-cleanup-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let boundary = Arc::new(FaultBoundary {
        owner: owner.clone(),
        next: AtomicU8::new(0),
    });
    let mut desktop = DesktopWorkspace::create(boundary.clone(), "History cleanup".into()).await?;
    let workspace = desktop.workspace_id();
    let repository = HistoryRepository::new(workspace, boundary.clone());
    let saved = desktop.create_http_request().await?;
    desktop.save_request(saved, None).await?;
    let dirty = desktop.create_http_request().await?;
    let original = desktop.opened_request(dirty)?;
    let entry = |index: usize, starred: bool| HistoryEntry {
        id: ExecutionId::new(),
        workspace_id: workspace,
        created_at_ms: index as i64,
        starred,
        request: RequestDefinition::empty_http(),
        status_text: None,
        duration_text: None,
        origin: HistoryOrigin::Native,
    };
    let mut ids = Vec::new();
    for index in 0..40 {
        let value = entry(index, index % 2 == 0);
        let revision = repository.insert(&value).await?;
        ids.push((value.id, revision));
    }
    let protected = repository
        .prepare_delete(HistoryDeleteScope::Selected(vec![ids[0].0]), false)
        .await?;
    assert_eq!(protected.summary().entries, 0);
    assert_eq!(protected.summary().retained_starred, 1);
    drop(protected);
    assert_eq!(
        repository
            .summaries(&HistoryFilter::default(), None)
            .await?
            .total,
        40
    );
    let stale = repository
        .prepare_delete(HistoryDeleteScope::All, false)
        .await?;
    assert_eq!(stale.summary().entries, 20);
    repository.set_starred(ids[1].0, ids[1].1, true).await?;
    assert!(matches!(
        repository.apply_delete(&stale).await,
        Err(StorageError::Conflict)
    ));
    assert_eq!(
        repository
            .summaries(&HistoryFilter::default(), None)
            .await?
            .total,
        40
    );
    assert_eq!(
        repository.reconcile_delete(&stale).await?,
        HistoryDeleteResolution::Changed
    );
    let before_failure = repository
        .prepare_delete(HistoryDeleteScope::All, false)
        .await?;
    boundary.next.store(1, Ordering::SeqCst);
    assert!(matches!(
        repository.apply_delete(&before_failure).await,
        Err(StorageError::Timeout)
    ));
    assert_eq!(
        repository.reconcile_delete(&before_failure).await?,
        HistoryDeleteResolution::Unchanged
    );
    let plan = repository
        .prepare_delete(
            HistoryDeleteScope::Filtered(HistoryFilter::default()),
            false,
        )
        .await?;
    assert_eq!(plan.summary().entries, 19);
    let later = entry(100, false);
    repository.insert(&later).await?;
    boundary.next.store(2, Ordering::SeqCst);
    assert!(matches!(
        repository.apply_delete(&plan).await,
        Err(StorageError::Timeout)
    ));
    assert_eq!(
        repository.reconcile_delete(&plan).await?,
        HistoryDeleteResolution::Deleted
    );
    assert!(repository.get(later.id).await?.is_some());
    assert_eq!(
        repository
            .summaries(&HistoryFilter::default(), None)
            .await?
            .total,
        22
    );
    let selected = repository
        .prepare_delete(HistoryDeleteScope::Selected(vec![ids[0].0, ids[2].0]), true)
        .await?;
    assert_eq!(selected.summary().starred, 2);
    repository.apply_delete(&selected).await?;
    assert_eq!(
        repository
            .summaries(&HistoryFilter::default(), None)
            .await?
            .total,
        20
    );
    let mut batch = Vec::new();
    for index in 0..1025 {
        let value = entry(1000 + index, false);
        batch.push(RecordMutation {
            key: DocumentKey::new(format!("native-history/{workspace}"), value.id.to_string())?,
            expected_revision: None,
            value: Some(serde_json::to_string(
                &serde_json::json!({"version":1,"entry":value}),
            )?),
        });
        if batch.len() == 64 || index == 1024 {
            owner.commit(&batch).await?;
            batch.clear();
        }
    }
    assert!(
        repository
            .prepare_delete(HistoryDeleteScope::All, true)
            .await
            .is_err()
    );
    assert_eq!(
        repository
            .summaries(&HistoryFilter::default(), None)
            .await?
            .total,
        1045
    );
    assert_eq!(desktop.opened_request(dirty)?, original);
    assert!(desktop.opened_request(saved)?.saved_revision.is_some());
    drop(desktop);
    drop(repository);
    drop(boundary);
    owner.close().await;
    let owner =
        TursoStorageClient::connect_existing(&executable, &database, StorageLimits::default())
            .await?;
    let desktop = DesktopWorkspace::load(workspace, Arc::new(owner.clone())).await?;
    assert_eq!(
        desktop.opened_request(dirty)?.definition,
        original.definition
    );
    assert!(desktop.opened_request(dirty)?.is_dirty);
    assert!(desktop.opened_request(saved)?.saved_revision.is_some());
    assert_eq!(
        desktop
            .history_page(&HistoryFilter::default(), None)
            .await?
            .total,
        1045
    );
    owner.close().await;
    let evidence = serde_json::json!({"cancel_without_writes":true,"starred_policy":true,"stale_plan_atomic_rejection":true,
        "new_entry_excluded":true,"selected_deletion":true,"oversized_scope_no_writes":true,"lost_ack_reconciled":true,
        "prewrite_failure_reconciled":true,"drafts_and_saved_requests_preserved":true,"restart":true,
        "scope":"Real Turso transactions with injected port acknowledgement failures; no external devices"});
    std::fs::write(
        directory.join("evidence.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{evidence}\nEvidence: {}", directory.display());
    Ok(())
}
