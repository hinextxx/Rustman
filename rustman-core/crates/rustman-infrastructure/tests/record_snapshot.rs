//! Logical snapshots cross the real daemon boundary and never open desktop data.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::DocumentKey,
    records::{RecordMutation, RecordSelector, RecordSnapshotScope, RecordStore},
    workspace_backup::{ArchiveInspection, ArchivePolicy, CaptureOptions, WorkspaceCapture},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn record_snapshot_preserves_exact_live_records_after_owner_restart() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let directory = std::env::temp_dir().join(format!(
        "rustman-snapshot-{}",
        rustman_application::domain::ExecutionId::new()
    ));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("snapshot.db");
    let selected = DocumentKey::new("workspace/a", "request").unwrap();
    let tombstone = DocumentKey::new("workspace/a", "deleted").unwrap();
    let foreign = DocumentKey::new("workspace/b", "request").unwrap();
    let scope = RecordSnapshotScope {
        selectors: vec![
            RecordSelector::NamespacePrefix("workspace/a".into()),
            RecordSelector::Key(selected.clone()),
        ],
    };
    let value = "{\"payload\":\"λ\\n\\\"\"}\r\n";
    for first in [true, false] {
        let client = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
            .await
            .unwrap();
        if first {
            client
                .commit(&[
                    RecordMutation {
                        key: selected.clone(),
                        expected_revision: None,
                        value: Some(value.into()),
                    },
                    RecordMutation {
                        key: tombstone.clone(),
                        expected_revision: None,
                        value: None,
                    },
                    RecordMutation {
                        key: foreign.clone(),
                        expected_revision: None,
                        value: Some("not included".into()),
                    },
                ])
                .await
                .unwrap();
        }
        let snapshot = client.snapshot(&scope).await.unwrap();
        assert_eq!(snapshot.records.len(), 1);
        assert_eq!(snapshot.records[0].0, selected);
        assert_eq!(snapshot.records[0].1.revision.value(), 1);
        assert_eq!(snapshot.records[0].1.value.as_deref(), Some(value));
        tokio::time::timeout(Duration::from_secs(5), client.close())
            .await
            .unwrap();
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_archive_is_stable_across_real_owner_restart() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let directory = std::env::temp_dir().join(format!(
        "rustman-workspace-archive-{}",
        rustman_application::domain::ExecutionId::new()
    ));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("workspace.db");
    let client = TursoStorageClient::create_new(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let mut desktop = DesktopWorkspace::create(Arc::new(client.clone()), "Archive fixture".into())
        .await
        .unwrap();
    let workspace = desktop.workspace_id();
    let collection = desktop
        .create_collection(None, "HTTP".into())
        .await
        .unwrap();
    let request = desktop.create_http_request().await.unwrap();
    desktop
        .save_request(request, Some(collection.value.id))
        .await
        .unwrap();
    let environment = desktop.create_environment("Private".into()).await.unwrap();
    desktop
        .add_environment_entry(
            environment.value.id,
            "token".into(),
            "archive-private-marker".into(),
        )
        .await
        .unwrap();
    desktop
        .select_environment(Some(environment.value.id))
        .await
        .unwrap();
    let capture = WorkspaceCapture::capture(
        Arc::new(client.clone()),
        workspace,
        CaptureOptions::default(),
        None,
    )
    .await
    .unwrap();
    let portable = capture.encode_archive(ArchivePolicy::Portable).unwrap();
    let plaintext = capture.encode_archive(ArchivePolicy::Plaintext).unwrap();
    assert!(!portable.contains("archive-private-marker"));
    assert!(plaintext.contains("archive-private-marker"));
    let summary = capture.summary().clone();
    let archive_path = directory.join("workspace-backup.json");
    rustman_infrastructure::export::write_workspace_archive(
        archive_path.clone(),
        capture,
        ArchivePolicy::Portable,
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(&archive_path).unwrap(), portable);
    drop(desktop);
    client.close().await;

    let reopened = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let capture = WorkspaceCapture::capture(
        Arc::new(reopened.clone()),
        workspace,
        CaptureOptions::default(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(capture.summary(), &summary);
    assert_eq!(
        capture.encode_archive(ArchivePolicy::Plaintext).unwrap(),
        plaintext
    );
    assert_eq!(
        capture.encode_archive(ArchivePolicy::Portable).unwrap(),
        portable
    );
    assert!(rustman_infrastructure::export::write_workspace_archive(
        archive_path.clone(),
        capture,
        ArchivePolicy::Plaintext,
    )
    .await
    .is_err());
    assert_eq!(std::fs::read_to_string(&archive_path).unwrap(), portable);
    let inspected = ArchiveInspection::parse(&portable, None).await.unwrap();
    assert_eq!(
        (
            inspected.capture().summary().requests,
            inspected.capture().summary().environments
        ),
        (1, 1)
    );
    reopened.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
