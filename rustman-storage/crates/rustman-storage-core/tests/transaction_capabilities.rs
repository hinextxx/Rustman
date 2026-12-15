//! Qualification tests for the pinned engine, not a replacement repository schema.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rustman_storage_core::TursoDocumentStore;
use turso::Builder;

struct TemporaryDatabase(PathBuf);

impl TemporaryDatabase {
    fn new() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rustman-storage-capability-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> PathBuf {
        self.0.join("database.db")
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn committed_document_survives_database_reopen() {
    let database = TemporaryDatabase::new();
    {
        let store = TursoDocumentStore::open(database.path()).await.unwrap();
        store
            .put_document("qualification", "draft", "captured editor content")
            .await
            .unwrap();
    }
    let reopened = TursoDocumentStore::open(database.path()).await.unwrap();
    assert_eq!(
        reopened
            .get_document("qualification", "draft")
            .await
            .unwrap()
            .unwrap()
            .value,
        "captured editor content"
    );
}

#[tokio::test]
async fn explicit_rollback_discards_all_writes_and_commit_keeps_them() {
    let database = Builder::new_local(":memory:").build().await.unwrap();
    let connection = database.connect().unwrap();
    connection
        .execute_batch("CREATE TABLE qualification (id INTEGER PRIMARY KEY, value TEXT);")
        .await
        .unwrap();
    connection.execute_batch("BEGIN IMMEDIATE; INSERT INTO qualification VALUES (1, 'first'); INSERT INTO qualification VALUES (2, 'second'); ROLLBACK;").await.unwrap();
    let mut rows = connection
        .query("SELECT COUNT(*) FROM qualification", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        0
    );
    drop(rows);
    connection.execute_batch("BEGIN IMMEDIATE; INSERT INTO qualification VALUES (1, 'first'); INSERT INTO qualification VALUES (2, 'second'); COMMIT;").await.unwrap();
    let mut rows = connection
        .query("SELECT COUNT(*) FROM qualification", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        2
    );
}

#[tokio::test]
async fn expected_revision_update_rejects_stale_writer() {
    let database = Builder::new_local(":memory:").build().await.unwrap();
    let connection = database.connect().unwrap();
    connection.execute_batch("CREATE TABLE qualification (id INTEGER PRIMARY KEY, revision INTEGER, value TEXT); INSERT INTO qualification VALUES (1, 0, 'initial');").await.unwrap();
    let changed = connection.execute("UPDATE qualification SET revision = 1, value = 'current' WHERE id = 1 AND revision = 0", ()).await.unwrap();
    assert_eq!(changed, 1);
    let changed = connection
        .execute(
            "UPDATE qualification SET revision = 1, value = 'stale' WHERE id = 1 AND revision = 0",
            (),
        )
        .await
        .unwrap();
    assert_eq!(changed, 0);
    let mut rows = connection
        .query("SELECT value FROM qualification WHERE id = 1", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap(),
        "current"
    );
}
