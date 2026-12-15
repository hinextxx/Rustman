use rustman_application::documents::{DocumentKey, DocumentStore};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::path::PathBuf;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn turso_process_acknowledges_writes_and_preserves_data_after_reopen() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let directory = std::env::temp_dir().join(format!(
        "rustman-async-storage-{}",
        rustman_application::domain::ExecutionId::new()
    ));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("rustman.db");
    let key = DocumentKey::new("qualification", "document").unwrap();
    let value = r#"{"revision":3,"name":"native async storage"}"#;
    for first in [true, false] {
        let client = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
            .await
            .unwrap();
        if first {
            client.save(&key, value).await.unwrap();
            assert!(
                TursoStorageClient::connect(&executable, &database, StorageLimits::default())
                    .await
                    .is_err(),
                "a second process must not open the same database"
            );
        }
        assert_eq!(client.load(&key).await.unwrap().as_deref(), Some(value));
        tokio::time::timeout(Duration::from_secs(5), client.close())
            .await
            .unwrap();
    }
    std::fs::remove_dir_all(directory).unwrap();
}
