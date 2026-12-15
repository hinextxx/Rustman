use rustman_application::{documents::DocumentKey, domain::WorkspaceId, records::RecordStore};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_storage_api::{
    records::{RecordKey, RecordMutation},
    StorageCommand, StorageRequest, StorageResponse, StorageResult,
};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn acknowledged_record_transaction_survives_abrupt_owner_termination() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let directory = std::env::temp_dir().join(format!("rustman-crash-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("crash-test.db");
    let mut child = Command::new(&executable)
        .arg("--database")
        .arg(&database)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let request = StorageRequest {
        id: 1,
        command: StorageCommand::CommitRecords {
            mutations: vec![
                RecordMutation {
                    key: RecordKey {
                        namespace: "crash-test".into(),
                        key: "saved".into(),
                    },
                    expected_revision: None,
                    value: Some("acknowledged definition".into()),
                },
                RecordMutation {
                    key: RecordKey {
                        namespace: "crash-test".into(),
                        key: "draft".into(),
                    },
                    expected_revision: None,
                    value: None,
                },
            ],
        },
    };
    input
        .write_all(format!("{}\n", serde_json::to_string(&request).unwrap()).as_bytes())
        .await
        .unwrap();
    input.flush().await.unwrap();
    let line = tokio::time::timeout(Duration::from_secs(10), output.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let response: StorageResponse = serde_json::from_str(&line).unwrap();
    assert_eq!(response.id, 1);
    assert_eq!(
        response.result,
        Some(StorageResult::Committed {
            revisions: vec![1, 1]
        })
    );
    // Kill only the child created above; do not exercise the graceful Shutdown path.
    child.start_kill().unwrap();
    tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .unwrap()
        .unwrap();
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let records = owner
        .read(&[
            DocumentKey::new("crash-test", "saved").unwrap(),
            DocumentKey::new("crash-test", "draft").unwrap(),
        ])
        .await
        .unwrap();
    assert_eq!(
        records[0].as_ref().unwrap().value.as_deref(),
        Some("acknowledged definition")
    );
    assert_eq!(records[0].as_ref().unwrap().revision.value(), 1);
    assert!(records[1].as_ref().unwrap().value.is_none());
    assert_eq!(records[1].as_ref().unwrap().revision.value(), 1);
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
