use std::path::PathBuf;

use rustman_storage_api::{
    StorageCommand, StorageFailureKind, StorageRequest, StorageResponse, StorageResult,
};
use rustman_storage_core::TursoDocumentStore;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("rustman-storaged: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let (mode, database_path) = database_path_from_args()?;
    let store = match mode {
        OpenMode::Open => TursoDocumentStore::open(database_path).await,
        OpenMode::CreateNew => TursoDocumentStore::create_new(database_path).await,
        OpenMode::Existing => TursoDocumentStore::open_existing(database_path).await,
    }
    .map_err(|error| error.to_string())?;
    serve(store).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenMode {
    Open,
    CreateNew,
    Existing,
}

fn database_path_from_args() -> Result<(OpenMode, PathBuf), String> {
    let mut args = std::env::args_os().skip(1);
    let Some(flag) = args.next() else {
        return Err("usage: rustman-storaged (--database|--create-new|--existing) <path>".into());
    };
    let mode = match flag.to_str() {
        Some("--database") => OpenMode::Open,
        Some("--create-new") => OpenMode::CreateNew,
        Some("--existing") => OpenMode::Existing,
        _ => return Err("expected --database, --create-new or --existing followed by a path".into()),
    };
    let path = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| "database path is missing".to_string())?;
    if args.next().is_some() {
        return Err("unexpected command-line argument".into());
    }
    Ok((mode, path))
}

async fn serve(store: TursoDocumentStore) -> Result<(), String> {
    let stdin = tokio::io::stdin();
    let mut input = BufReader::new(stdin);
    let mut stdout = tokio::io::stdout();
    loop {
        let mut line = String::new();
        let read = (&mut input)
            .take(MAX_FRAME_BYTES as u64 + 1)
            .read_line(&mut line)
            .await
            .map_err(|_| "Invalid request frame")?;
        if read == 0 {
            return Ok(());
        }
        if read > MAX_FRAME_BYTES {
            return Err("Request frame exceeds the storage limit".into());
        }
        let response = match serde_json::from_str::<StorageRequest>(&line) {
            Ok(request) => handle_request(&store, request).await,
            Err(_) => {
                StorageResponse::failure(0, StorageFailureKind::Protocol, "Invalid request frame")
            }
        };
        let mut encoded = serde_json::to_vec(&response).map_err(|error| error.to_string())?;
        if encoded.len() > MAX_FRAME_BYTES {
            encoded = serde_json::to_vec(&StorageResponse::failure(
                response.id,
                StorageFailureKind::InvalidRequest,
                "Response frame exceeds the storage limit; request fewer records",
            ))
            .map_err(|error| error.to_string())?;
        }
        stdout
            .write_all(&encoded)
            .await
            .map_err(|error| error.to_string())?;
        stdout
            .write_all(b"\n")
            .await
            .map_err(|error| error.to_string())?;
        stdout.flush().await.map_err(|error| error.to_string())?;
        if matches!(response.result, Some(StorageResult::Shutdown)) {
            return Ok(());
        }
    }
}

async fn handle_request(store: &TursoDocumentStore, request: StorageRequest) -> StorageResponse {
    let result = match request.command {
        StorageCommand::Health => {
            store
                .schema_version()
                .await
                .map(|schema_version| StorageResult::Health {
                    engine: "turso".into(),
                    schema_version,
                    protocol_version: rustman_storage_api::STORAGE_PROTOCOL_VERSION,
                })
        }
        StorageCommand::GetDocument { namespace, key } => store
            .get_document(&namespace, &key)
            .await
            .map(|document| StorageResult::Document { document }),
        StorageCommand::PutDocument {
            namespace,
            key,
            value,
        } => store
            .put_document(&namespace, &key, &value)
            .await
            .map(|()| StorageResult::Stored),
        StorageCommand::DeleteDocument { namespace, key } => store
            .delete_document(&namespace, &key)
            .await
            .map(|existed| StorageResult::Deleted { existed }),
        StorageCommand::ListDocuments { namespace } => store
            .list_documents(&namespace)
            .await
            .map(|documents| StorageResult::Documents { documents }),
        StorageCommand::ReadRecords { keys } => store
            .read_records(&keys)
            .await
            .map(|records| StorageResult::Records { records }),
        StorageCommand::ListRecords { query } => store
            .list_records(&query)
            .await
            .map(|(records, next)| StorageResult::RecordPage { records, next }),
        StorageCommand::SummarizeRecords { query } => store
            .summarize_records(&query)
            .await
            .map(|page| StorageResult::RecordSummaries { page }),
        StorageCommand::SnapshotRecords { scope } => store
            .snapshot_records(&scope)
            .await
            .map(|records| StorageResult::RecordSnapshot { records }),
        StorageCommand::RestoreRecords { scope, records } => store
            .restore_records(&scope, &records)
            .await
            .map(|records| StorageResult::Restored { records }),
        StorageCommand::CommitRecords { mutations } => store
            .commit_records(&mutations)
            .await
            .map(|revisions| StorageResult::Committed { revisions }),
        StorageCommand::Shutdown => {
            return StorageResponse::success(request.id, StorageResult::Shutdown)
        }
    };
    match result {
        Ok(result) => StorageResponse::success(request.id, result),
        Err(rustman_storage_core::StorageError::Conflict) => {
            StorageResponse::success(request.id, StorageResult::Conflict)
        }
        Err(rustman_storage_core::StorageError::InvalidRecords) => StorageResponse::failure(
            request.id,
            StorageFailureKind::InvalidRequest,
            "Invalid or oversized record transaction",
        ),
        Err(rustman_storage_core::StorageError::RestoreRequiresFreshTarget) => StorageResponse::failure(
            request.id, StorageFailureKind::InvalidRequest,
            "Restore requires a create-new owner with no existing data",
        ),
        Err(error) => {
            StorageResponse::failure(request.id, StorageFailureKind::Database, error.to_string())
        }
    }
}
