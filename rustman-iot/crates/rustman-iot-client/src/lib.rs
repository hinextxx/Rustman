use std::path::Path;
use std::process::Stdio;

use rustman_iot_api::{
    BackendCommand, BackendFailureKind, BackendOutcome, BackendRequest, BackendResult,
};
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("backend I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("backend message was invalid: {0}")]
    Protocol(#[from] serde_json::Error),
    #[error("backend closed the response stream")]
    Closed,
    #[error("backend response id {actual} did not match request id {expected}")]
    ResponseMismatch { expected: u64, actual: u64 },
    #[error("backend rejected the request ({kind:?}): {message}")]
    Backend {
        kind: BackendFailureKind,
        message: String,
    },
    #[error("backend process did not expose piped standard I/O")]
    MissingPipe,
}

pub struct JsonLineClient<R, W> {
    reader: R,
    writer: W,
    next_request_id: u64,
}

impl<R, W> JsonLineClient<R, W>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer,
            next_request_id: 1,
        }
    }

    /// Sends one request and waits for its matching response.
    ///
    /// # Errors
    ///
    /// Returns an error for transport failures, malformed responses, mismatched IDs, and backend
    /// failures.
    pub async fn request(&mut self, command: BackendCommand) -> Result<BackendResult, ClientError> {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1);
        let request = BackendRequest { id, command };
        let mut encoded = serde_json::to_vec(&request)?;
        encoded.push(b'\n');
        self.writer.write_all(&encoded).await?;
        self.writer.flush().await?;

        let mut response_line = String::new();
        if self.reader.read_line(&mut response_line).await? == 0 {
            return Err(ClientError::Closed);
        }
        let response = serde_json::from_str::<rustman_iot_api::BackendResponse>(&response_line)?;
        if response.id != id {
            return Err(ClientError::ResponseMismatch {
                expected: id,
                actual: response.id,
            });
        }
        match response.outcome {
            BackendOutcome::Ok(result) => Ok(result),
            BackendOutcome::Error(failure) => Err(ClientError::Backend {
                kind: failure.kind,
                message: failure.message,
            }),
        }
    }
}

pub struct ChildBackendClient {
    child: Option<Child>,
    transport: Option<JsonLineClient<BufReader<ChildStdout>, ChildStdin>>,
}

impl ChildBackendClient {
    /// Launches a `rustman-iotd` binary with piped standard I/O.
    ///
    /// # Errors
    ///
    /// Returns an error when the process cannot be spawned or its pipes are unavailable.
    pub fn spawn(program: impl AsRef<Path>) -> Result<Self, ClientError> {
        let mut child = Command::new(program.as_ref())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child.stdin.take().ok_or(ClientError::MissingPipe)?;
        let stdout = child.stdout.take().ok_or(ClientError::MissingPipe)?;
        Ok(Self {
            child: Some(child),
            transport: Some(JsonLineClient::new(BufReader::new(stdout), stdin)),
        })
    }

    /// Sends a typed command to the child backend.
    ///
    /// # Errors
    ///
    /// Returns an error for transport, protocol, or backend failures.
    pub async fn request(&mut self, command: BackendCommand) -> Result<BackendResult, ClientError> {
        self.transport
            .as_mut()
            .ok_or(ClientError::Closed)?
            .request(command)
            .await
    }

    /// Terminates the child process and waits for it to exit.
    ///
    /// # Errors
    ///
    /// Returns an error when termination or process waiting fails.
    pub async fn shutdown(mut self) -> Result<(), ClientError> {
        drop(self.transport.take());
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        if let Ok(result) =
            tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await
        {
            result?;
        } else {
            child.kill().await?;
            child.wait().await?;
        }
        Ok(())
    }
}

impl Drop for ChildBackendClient {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.start_kill();
        }
    }
}
