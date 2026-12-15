//! Isolated production-Turso payload-example lifecycle and archive qualification.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        WorkspaceId,
        request::{HttpBody, ProtocolDefinition, RequestDefinition},
    },
    payload_examples::{PayloadExample, PayloadExampleRepository},
    records::{RecordQuery, RecordStore},
    workspace_backup::{ArchiveInspection, ArchivePolicy, CaptureOptions},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("missing storage executable")?);
    let root = PathBuf::from(args.next().ok_or("missing isolated artifact root")?);
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Usage: payload_examples STORAGED ARTIFACTS".into());
    }
    let directory = root.join(format!("payload-examples-{}", WorkspaceId::new()));
    std::fs::create_dir_all(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Payload examples".into()).await?;
    let request = workspace
        .create_definition(RequestDefinition::empty_http())
        .await?;
    let repository = workspace.payload_examples();
    assert!(repository.load(request).await.is_err());
    workspace.save_request(request, None).await?;
    let before = workspace.opened_request(request)?;
    let example = PayloadExample {
        name: "Manual JSON".into(),
        body: HttpBody::Text {
            content: "{\"id\":9007199254740993}".into(),
            media_type: Some("application/json".into()),
        },
    };
    let saved = repository
        .replace(request, None, vec![example.clone()])
        .await?;
    assert_eq!(
        workspace.opened_request(request)?.saved_revision,
        before.saved_revision
    );
    assert_eq!(workspace.opened_request(request)?.is_dirty, before.is_dirty);
    assert!(matches!(
        repository.replace(request, None, vec![]).await,
        Err(StorageError::Conflict)
    ));
    assert!(
        repository
            .replace(
                request,
                saved.revision,
                vec![example.clone(), example.clone()]
            )
            .await
            .is_err()
    );
    let mut too_large = example.clone();
    too_large.body = HttpBody::Text {
        content: "x".repeat(17 * 1024),
        media_type: None,
    };
    assert!(
        repository
            .replace(request, saved.revision, vec![too_large])
            .await
            .is_err()
    );
    let mut file = example.clone();
    file.body = HttpBody::File {
        path: "/not/read".into(),
    };
    assert!(
        repository
            .replace(request, saved.revision, vec![file])
            .await
            .is_err()
    );
    let other = DesktopWorkspace::create(Arc::new(owner.clone()), "Other scope".into()).await?;
    assert!(other.payload_examples().load(request).await.is_err());
    let capture = workspace
        .capture_backup(CaptureOptions::default(), None)
        .await?;
    let archive = capture.encode_archive(ArchivePolicy::Portable)?;
    assert!(archive.contains("native-payload-examples"));
    ArchiveInspection::parse(&archive, None).await?;
    std::fs::write(directory.join("workspace.json"), archive)?;
    let loaded = repository.load(request).await?;
    assert_eq!(loaded.entries, vec![example.clone()]);
    let mut draft = before.definition;
    let ProtocolDefinition::Http(http) = &mut draft.protocol else {
        unreachable!()
    };
    http.body = example.body.clone();
    workspace
        .edit_request(request, before.edit_revision, draft)
        .await?;
    assert!(workspace.opened_request(request)?.is_dirty);
    let projection = workspace.projection().await?;
    let ProtocolDefinition::Http(http) =
        &projection.workspace.requests[0].saved.definition.protocol
    else {
        unreachable!()
    };
    assert!(matches!(http.body, HttpBody::None));
    let workspace_id = workspace.workspace_id();
    owner.close().await;
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace = DesktopWorkspace::load(workspace_id, Arc::new(owner.clone())).await?;
    assert!(workspace.opened_request(request)?.is_dirty);
    let repository = workspace.payload_examples();
    assert_eq!(repository.load(request).await?.entries, vec![example]);
    let removed = repository.replace(request, loaded.revision, vec![]).await?;
    assert!(removed.entries.is_empty() && removed.revision != loaded.revision);
    // Reusing the request-owned tombstone must retain optimistic concurrency.
    let restored = repository
        .replace(request, removed.revision, loaded.entries)
        .await?;
    workspace.delete_request(request).await?;
    let page = owner
        .list(&RecordQuery {
            namespace: format!("native-payload-examples/{workspace_id}"),
            after: None,
            limit: 64,
        })
        .await?;
    assert!(page.records.is_empty());
    let repository = PayloadExampleRepository::new(workspace_id, Arc::new(owner.clone()));
    assert!(
        repository
            .replace(request, restored.revision, restored.entries)
            .await
            .is_err()
    );
    use rustman_application::{captured_payload::{CapturedKind, CapturedPayload}, payload_examples::OperationPayload};
    let mut operation_requests = Vec::new();
    for (protocol, payload) in [
        (ProtocolDefinition::Serial(Default::default()), CapturedPayload { kind: CapturedKind::Serial, bytes: vec![0, 255, 10] }),
        (ProtocolDefinition::SocketIo(Default::default()), CapturedPayload::socketio_argument(br#"["echo",{"text":"hello"}]"#)?),
    ] {
        let id = workspace.create_definition(RequestDefinition::new("Reuse fixture", protocol)).await?;
        workspace.save_request(id, None).await?;
        let example = PayloadExample { name: "Captured".into(), body: OperationPayload::Captured(payload) };
        workspace.operation_examples().replace(id, None, vec![example.clone()]).await?;
        operation_requests.push((id, example));
    }
    owner.close().await;
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace = DesktopWorkspace::load(workspace_id, Arc::new(owner.clone())).await?;
    for (id, expected) in operation_requests {
        assert_eq!(workspace.operation_examples().load(id).await?.entries, vec![expected]);
    }
    owner.close().await;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: saved ownership, independent revisions, conflict/size/file/name/scope rejection, portable archive validation, draft-only application, restart, tombstone reuse, deletion cascade and exact Serial/Socket.IO example restart\n",
    )?;
    println!("PASS: payload examples {}", directory.display());
    Ok(())
}
