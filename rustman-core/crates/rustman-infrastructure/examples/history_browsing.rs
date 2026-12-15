//! Finite production-Turso qualification with inert synthetic history and no network traffic.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::DocumentKey,
    domain::{
        ExecutionId, WorkspaceId,
        history::{HistoryEntry, HistoryOrigin},
        request::{HttpBody, ProtocolDefinition, RequestDefinition},
    },
    history::{HISTORY_PAGE_SIZE, HistoryFilter, HistoryRepository},
    records::{RecordMutation, RecordStore, RecordStoreHandle},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(240), qualify()).await?
}

async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("missing storage executable")?);
    let root = PathBuf::from(args.next().ok_or("missing artifact root")?).canonicalize()?;
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Usage: history_browsing STORAGED ARTIFACTS".into());
    }
    let directory = root.join(format!("history-browsing-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let records: RecordStoreHandle = Arc::new(owner.clone());
    let desktop = DesktopWorkspace::create(records.clone(), "History qualification".into()).await?;
    let workspace = desktop.workspace_id();
    let repository = HistoryRepository::new(workspace, records);
    let mut expected = Vec::new();
    let mut mutations = Vec::new();
    let mut stored_bytes = 0;
    for index in 0..3000 {
        let mut request = RequestDefinition::empty_http();
        request.name = format!("Fixture {index:04}");
        if let ProtocolDefinition::Http(http) = &mut request.protocol {
            http.url = format!("http://127.0.0.1:9/inert/{index}");
            http.body = HttpBody::Text {
                content: "x".repeat(4096),
                media_type: None,
            };
        }
        let entry = HistoryEntry {
            id: ExecutionId::new(),
            workspace_id: workspace,
            created_at_ms: 1_700_000_000_000 + index / 3,
            starred: index % 7 == 0,
            request,
            status_text: Some("200 OK".into()),
            duration_text: Some("1 ms".into()),
            origin: HistoryOrigin::Native,
        };
        entry.validate()?;
        expected.push((entry.created_at_ms, entry.id.to_string()));
        let value = serde_json::to_string(&serde_json::json!({"version": 1, "entry": entry}))?;
        stored_bytes += value.len();
        mutations.push(RecordMutation {
            key: DocumentKey::new(format!("native-history/{workspace}"), entry.id.to_string())?,
            expected_revision: None,
            value: Some(value),
        });
        if mutations.len() == 64 || index == 2999 {
            owner.commit(&mutations).await?;
            mutations.clear();
        }
    }
    expected.sort_by(|a, b| b.cmp(a));
    let started = Instant::now();
    let navigation = desktop.navigation_projection().await?;
    assert!(navigation.workspace.history.is_empty());
    let navigation_ms = started.elapsed().as_secs_f64() * 1000.;
    let started = Instant::now();
    let first = repository
        .summaries(&HistoryFilter::default(), None)
        .await?;
    let first_page_ms = started.elapsed().as_secs_f64() * 1000.;
    assert_eq!(first.total, 3000);
    assert_eq!(first.items.len(), usize::from(HISTORY_PAGE_SIZE));
    let first_ids: Vec<_> = first.items.iter().map(|r| r.id).collect();
    let before_inspection = desktop.navigation_projection().await?.desktop;
    for _ in 0..3 {
        let detail = desktop.inspect_history(first_ids[0]).await?;
        assert_eq!(detail.value.request.name, first.items[0].name);
    }
    let after_inspection = desktop.navigation_projection().await?;
    assert_eq!(
        before_inspection.revision,
        after_inspection.desktop.revision
    );
    assert_eq!(before_inspection.value, after_inspection.desktop.value);
    assert!(
        after_inspection.open_requests.is_empty()
            && after_inspection.workspace.recovery_drafts.is_empty()
    );
    let mut cursor = None;
    let mut observed = Vec::new();
    let mut summary_bytes = 0;
    let traversal = Instant::now();
    loop {
        let page = repository
            .summaries(&HistoryFilter::default(), cursor)
            .await?;
        assert_eq!(page.total, 3000);
        for item in page.items {
            summary_bytes += item.name.len()
                + item.endpoint.len()
                + item.method.len()
                + item.protocol.len()
                + item.status.as_ref().map_or(0, String::len)
                + item.duration.as_ref().map_or(0, String::len)
                + 64;
            observed.push((item.created_at_ms, item.id.to_string()));
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    let traversal_ms = traversal.elapsed().as_secs_f64() * 1000.;
    assert_eq!(observed, expected);
    assert_eq!(observed.iter().collect::<HashSet<_>>().len(), 3000);
    let starred = repository
        .summaries(
            &HistoryFilter {
                starred_only: true,
                ..Default::default()
            },
            None,
        )
        .await?;
    assert_eq!(starred.total, 429);
    let name = repository
        .summaries(
            &HistoryFilter {
                search: "FIXTURE 001".into(),
                ..Default::default()
            },
            None,
        )
        .await?;
    assert_eq!(name.total, 10);
    let endpoint = repository
        .summaries(
            &HistoryFilter {
                search: "/inert/2999".into(),
                protocol: Some("http".into()),
                ..Default::default()
            },
            None,
        )
        .await?;
    assert_eq!(endpoint.total, 1);
    assert_eq!(
        repository
            .summaries(
                &HistoryFilter {
                    protocol: Some("mqtt".into()),
                    ..Default::default()
                },
                None
            )
            .await?
            .total,
        0
    );
    let detail = repository
        .get(first_ids[0])
        .await?
        .ok_or("missing detail")?;
    assert_eq!(detail.value.request.name, first.items[0].name);
    repository
        .set_starred(detail.value.id, detail.revision, !detail.value.starred)
        .await?;
    let refreshed = repository
        .summaries(&HistoryFilter::default(), None)
        .await?;
    assert_eq!(refreshed.items[0].starred, !detail.value.starred);
    drop(repository);
    drop(desktop);
    owner.close().await;
    let reopened =
        TursoStorageClient::connect_existing(&executable, &database, StorageLimits::default())
            .await?;
    let records: RecordStoreHandle = Arc::new(reopened.clone());
    let repository = HistoryRepository::new(workspace, records);
    let page = repository
        .summaries(&HistoryFilter::default(), None)
        .await?;
    assert_eq!(page.total, 3000);
    assert_eq!(
        page.items.iter().map(|r| r.id).collect::<Vec<_>>(),
        first_ids
    );
    reopened.close().await;
    let evidence = serde_json::json!({"records":3000,"stored_document_bytes":stored_bytes,"summary_content_bytes":summary_bytes,
        "navigation_ms":navigation_ms,"first_page_ms":first_page_ms,"traversal_ms":traversal_ms,
        "page_size":HISTORY_PAGE_SIZE,"duplicate_timestamps":true,"search_and_filters":true,"restart":true,
        "scope":"Internal synthetic storage qualification; no protocol or external device evidence"});
    std::fs::write(
        directory.join("evidence.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{}\nEvidence: {}", evidence, directory.display());
    Ok(())
}
