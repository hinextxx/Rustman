use std::num::NonZeroUsize;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use rustman_application::documents::{DocumentKey, DocumentStore, StorageError};
use rustman_storage_api::{
    StorageCommand, StorageRequest, StorageResponse, StorageResult, STORAGE_SCHEMA_VERSION,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{timeout, timeout_at, Instant};
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub struct StorageLimits {
    pub pending: NonZeroUsize,
    pub frame_bytes: NonZeroUsize,
    pub request_timeout: Duration,
    pub shutdown_timeout: Duration,
}

impl Default for StorageLimits {
    fn default() -> Self {
        Self {
            pending: NonZeroUsize::new(32).unwrap(),
            frame_bytes: NonZeroUsize::new(16 * 1024 * 1024).unwrap(),
            request_timeout: Duration::from_secs(5),
            shutdown_timeout: Duration::from_secs(1),
        }
    }
}

struct Pending {
    command: StorageCommand,
    deadline: Instant,
    reply: oneshot::Sender<Result<StorageResult, StorageError>>,
}

struct Shared {
    requests: mpsc::Sender<Pending>,
    stop: CancellationToken,
    closed: watch::Receiver<bool>,
    limits: StorageLimits,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[derive(Clone)]
pub struct TursoStorageClient(Arc<Shared>);

impl TursoStorageClient {
    /// Paths are explicit: no checkout search, migration, fallback database, or silent restart.
    pub async fn connect(
        executable: &Path,
        database: &Path,
        limits: StorageLimits,
    ) -> Result<Self, StorageError> {
        crate::workspace_restore::reject_pending(database).await?;
        Self::connect_with_mode(executable, database, limits, "--database").await
    }

    /// Opens a selected workspace without creating a database or migrating its schema.
    pub async fn connect_existing(
        executable: &Path,
        database: &Path,
        limits: StorageLimits,
    ) -> Result<Self, StorageError> {
        crate::workspace_restore::reject_pending(database).await?;
        Self::connect_with_mode(executable, database, limits, "--existing").await
    }

    pub(crate) async fn reopen_restore_target(executable: &Path, database: &Path, limits: StorageLimits) -> Result<Self, StorageError> {
        Self::connect_with_mode(executable, database, limits, "--database").await
    }

    /// Starts a storage owner that refuses to open an existing or non-empty target.
    pub async fn create_new(
        executable: &Path,
        database: &Path,
        limits: StorageLimits,
    ) -> Result<Self, StorageError> {
        Self::connect_with_mode(executable, database, limits, "--create-new").await
    }

    async fn connect_with_mode(
        executable: &Path,
        database: &Path,
        limits: StorageLimits,
        mode: &str,
    ) -> Result<Self, StorageError> {
        if !executable.is_absolute()
            || !database.is_absolute()
            || limits.request_timeout.is_zero()
            || limits.shutdown_timeout.is_zero()
        {
            return Err(StorageError::InvalidInput(
                "Absolute storage paths and nonzero deadlines are required".into(),
            ));
        }
        let mut child = Command::new(executable)
            .arg(mode)
            .arg(database)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| StorageError::Unavailable)?;
        let stdin = child.stdin.take().ok_or(StorageError::Unavailable)?;
        let stdout = child.stdout.take().ok_or(StorageError::Unavailable)?;
        let mut wire = Wire::new(stdout, stdin, limits.frame_bytes.get());
        let health = timeout(limits.request_timeout, wire.request(StorageCommand::Health)).await;
        match health {
            Ok(Ok(_)) => Ok(Self::spawn(wire, Some(child), limits)),
            result => {
                let error = result.unwrap_or(Err(StorageError::Timeout)).unwrap_err();
                let _ = child.start_kill();
                let _ = timeout(limits.shutdown_timeout, child.wait()).await;
                Err(error)
            }
        }
    }

    fn spawn(wire: Wire, child: Option<Child>, limits: StorageLimits) -> Self {
        let (requests, receiver) = mpsc::channel(limits.pending.get());
        let stop = CancellationToken::new();
        let (closed_tx, closed) = watch::channel(false);
        tokio::spawn(worker(
            wire,
            child,
            receiver,
            stop.clone(),
            closed_tx,
            limits,
        ));
        Self(Arc::new(Shared {
            requests,
            stop,
            closed,
            limits,
        }))
    }

    pub(super) async fn request(
        &self,
        command: StorageCommand,
    ) -> Result<StorageResult, StorageError> {
        if self.0.stop.is_cancelled() {
            return Err(StorageError::Unavailable);
        }
        let deadline = Instant::now() + self.0.limits.request_timeout;
        let (reply, result) = oneshot::channel();
        self.0
            .requests
            .try_send(Pending {
                command,
                deadline,
                reply,
            })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => StorageError::Busy,
                mpsc::error::TrySendError::Closed(_) => StorageError::Unavailable,
            })?;
        timeout_at(deadline, result)
            .await
            .map_err(|_| StorageError::Timeout)?
            .map_err(|_| StorageError::Unavailable)?
    }

    /// Stops this client and all its clones; waits for bounded owned-child cleanup.
    pub async fn close(&self) {
        self.0.stop.cancel();
        let mut closed = self.0.closed.clone();
        while !*closed.borrow_and_update() {
            if closed.changed().await.is_err() {
                break;
            }
        }
    }
}

#[async_trait]
impl DocumentStore for TursoStorageClient {
    async fn load(&self, key: &DocumentKey) -> Result<Option<String>, StorageError> {
        match self
            .request(StorageCommand::GetDocument {
                namespace: key.namespace().into(),
                key: key.key().into(),
            })
            .await?
        {
            StorageResult::Document { document } => Ok(document.map(|document| document.value)),
            _ => Err(StorageError::Protocol("Unexpected load response".into())),
        }
    }
    async fn save(&self, key: &DocumentKey, value: &str) -> Result<(), StorageError> {
        if value.len() > self.0.limits.frame_bytes.get() {
            return Err(StorageError::InvalidInput(
                "Document exceeds the storage frame limit".into(),
            ));
        }
        match self
            .request(StorageCommand::PutDocument {
                namespace: key.namespace().into(),
                key: key.key().into(),
                value: value.into(),
            })
            .await?
        {
            StorageResult::Stored => Ok(()),
            _ => Err(StorageError::Protocol("Unexpected save response".into())),
        }
    }
}

type Reader = Box<dyn AsyncRead + Send + Unpin>;
type Writer = Box<dyn AsyncWrite + Send + Unpin>;
struct Wire {
    output: FramedRead<Reader, LinesCodec>,
    input: FramedWrite<Writer, LinesCodec>,
    next_id: u64,
    max_frame: usize,
}

impl Wire {
    fn new(
        reader: impl AsyncRead + Send + Unpin + 'static,
        writer: impl AsyncWrite + Send + Unpin + 'static,
        max_frame: usize,
    ) -> Self {
        Self {
            output: FramedRead::new(Box::new(reader), LinesCodec::new_with_max_length(max_frame)),
            input: FramedWrite::new(Box::new(writer), LinesCodec::new()),
            next_id: 1,
            max_frame,
        }
    }

    async fn request(&mut self, command: StorageCommand) -> Result<StorageResult, StorageError> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| StorageError::Protocol("Storage request identity exhausted".into()))?;
        let request = StorageRequest { id, command };
        let encoded = serde_json::to_string(&request)
            .map_err(|_| StorageError::InvalidInput("Storage request cannot be encoded".into()))?;
        if encoded.len() > self.max_frame {
            return Err(StorageError::InvalidInput(
                "Encoded document exceeds the storage frame limit".into(),
            ));
        }
        self.input
            .send(encoded)
            .await
            .map_err(|_| StorageError::Unavailable)?;
        let line = self
            .output
            .next()
            .await
            .ok_or(StorageError::Unavailable)?
            .map_err(|_| {
                StorageError::Protocol("Invalid or oversized storage response frame".into())
            })?;
        let response: StorageResponse = serde_json::from_str(&line)
            .map_err(|_| StorageError::Protocol("Malformed storage response".into()))?;
        if response.id != id {
            return Err(StorageError::Protocol(
                "Storage response identity mismatch".into(),
            ));
        }
        let result = match (response.result, response.error) {
            (Some(result), None) => result,
            (None, Some(error)) => {
                return Err(match error.kind {
                    rustman_storage_api::StorageFailureKind::InvalidRequest => {
                        StorageError::InvalidInput(error.message)
                    }
                    _ => StorageError::Backend(error.message),
                })
            }
            _ => {
                return Err(StorageError::Protocol(
                    "Storage response must contain exactly one outcome".into(),
                ))
            }
        };
        let valid = match (&request.command, &result) {
            (StorageCommand::SnapshotRecords { scope }, StorageResult::RecordSnapshot { records }) => scope.accepts_snapshot(records),
            (
                StorageCommand::Health,
                StorageResult::Health {
                    engine,
                    schema_version,
                    protocol_version,
                },
            ) => {
                engine == "turso"
                    && *schema_version == STORAGE_SCHEMA_VERSION
                    && *protocol_version == rustman_storage_api::STORAGE_PROTOCOL_VERSION
            }
            (
                StorageCommand::GetDocument { namespace, key },
                StorageResult::Document { document },
            ) => document
                .as_ref()
                .is_none_or(|doc| &doc.namespace == namespace && &doc.key == key),
            (StorageCommand::ReadRecords { keys }, StorageResult::Records { records }) => {
                keys.len() == records.len()
                    && keys.iter().zip(records).all(|(key, record)| {
                        record.as_ref().is_none_or(|record| {
                            &record.key == key
                                && record.revision > 0
                                && record.revision <= rustman_storage_api::records::MAX_REVISION
                        })
                    })
            }
            (
                StorageCommand::CommitRecords { mutations },
                StorageResult::Committed { revisions },
            ) => {
                mutations.len() == revisions.len()
                    && mutations.iter().zip(revisions).all(|(mutation, revision)| {
                        mutation.expected_revision.unwrap_or(0).checked_add(1) == Some(*revision)
                    })
            }
            (StorageCommand::CommitRecords { .. }, StorageResult::Conflict) => true,
            (StorageCommand::RestoreRecords { records, .. }, StorageResult::Restored { records: count }) => records.len() == *count,
            (
                StorageCommand::ListRecords { query },
                StorageResult::RecordPage { records, next },
            ) => query.accepts_page(records, next.as_deref()),
            (StorageCommand::SummarizeRecords { query }, StorageResult::RecordSummaries { page }) => query.accepts_page(page),
            (StorageCommand::PutDocument { .. }, StorageResult::Stored)
            | (StorageCommand::Shutdown, StorageResult::Shutdown) => true,
            _ => false,
        };
        if !valid {
            return Err(StorageError::Protocol(
                "Storage result does not match the request or supported schema".into(),
            ));
        }
        Ok(result)
    }
}

async fn worker(
    mut wire: Wire,
    mut child: Option<Child>,
    mut requests: mpsc::Receiver<Pending>,
    stop: CancellationToken,
    closed: watch::Sender<bool>,
    limits: StorageLimits,
) {
    let mut healthy = true;
    loop {
        let pending = tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            pending = requests.recv() => match pending { Some(pending) => pending, None => break },
        };
        if pending.reply.is_closed() {
            continue;
        }
        if pending.deadline <= Instant::now() {
            let _ = pending.reply.send(Err(StorageError::Timeout));
            continue;
        }
        let result = tokio::select! {
            biased;
            _ = stop.cancelled() => { healthy = false; break; },
            result = timeout_at(pending.deadline, wire.request(pending.command)) => result.unwrap_or(Err(StorageError::Timeout)),
        };
        // A timed-out exchange must never lend its late response to another caller.
        healthy = !matches!(
            result,
            Err(StorageError::Timeout | StorageError::Unavailable | StorageError::Protocol(_))
        );
        let _ = pending.reply.send(result);
        if !healthy {
            break;
        }
    }
    stop.cancel();
    requests.close();
    while let Ok(pending) = requests.try_recv() {
        let _ = pending.reply.send(Err(StorageError::Unavailable));
    }
    if healthy {
        let _ = timeout(
            limits.shutdown_timeout,
            wire.request(StorageCommand::Shutdown),
        )
        .await;
    }
    drop(wire);
    if let Some(child) = &mut child {
        if timeout(limits.shutdown_timeout, child.wait())
            .await
            .is_err()
        {
            let _ = child.start_kill();
            let _ = timeout(limits.shutdown_timeout, child.wait()).await;
        }
    }
    let _ = closed.send(true);
}
