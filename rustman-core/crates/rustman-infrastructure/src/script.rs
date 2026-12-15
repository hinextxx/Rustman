//! Process-isolated implementation of the request script execution port.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rustman_script_api::{
    MAX_WORKER_INPUT_BYTES, MAX_WORKER_OUTPUT_BYTES, SCRIPT_PROTOCOL_VERSION,
    SCRIPT_WORKER_ARGUMENT, SCRIPT_WORKER_READY, ScriptExecutionError, ScriptExecutor, ScriptInput,
    ScriptOutput, WorkerFault, WorkerRequest, WorkerResponse, WorkerStage,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const DEFAULT_SCRIPT_TIMEOUT: Duration = Duration::from_secs(2);

mod installation;

/// Elapsed milestones only. No script, result, credential or path is retained.
#[derive(Clone, Debug, Default)]
pub struct WorkerTimings {
    pub spawned: Option<Duration>,
    pub ready: Option<Duration>,
    pub input_sent: Option<Duration>,
    pub output_received: Option<Duration>,
    pub completed: Duration,
}

pub struct WorkerObservation {
    pub result: Result<ScriptOutput, ScriptExecutionError>,
    pub timings: WorkerTimings,
}

#[derive(Clone)]
pub struct ScriptWorkerClient {
    executable: Result<PathBuf, ScriptExecutionError>,
    timeout: Duration,
}

impl ScriptWorkerClient {
    pub fn installed() -> Self {
        match std::env::current_exe() {
            Ok(host) => Self::for_host(&host),
            Err(_) => Self {
                executable: Err(ScriptExecutionError::Unavailable),
                timeout: DEFAULT_SCRIPT_TIMEOUT,
            },
        }
    }

    pub fn for_host(host: &Path) -> Self {
        Self {
            executable: installation::resolve(
                host,
                Path::new(env!("CARGO_MANIFEST_DIR")),
                std::env::var_os("RUSTMAN_SCRIPT_WORKER").as_deref(),
            )
            .ok_or(ScriptExecutionError::Unavailable),
            timeout: DEFAULT_SCRIPT_TIMEOUT,
        }
    }

    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: Ok(executable.into()),
            timeout: DEFAULT_SCRIPT_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn executable(&self) -> Result<&Path, &ScriptExecutionError> {
        self.executable.as_deref()
    }

    /// Opt-in diagnostics use the same execution path and deadline as the GUI.
    pub async fn execute_observed(
        &self,
        input: ScriptInput,
        cancellation: CancellationToken,
    ) -> WorkerObservation {
        let started = Instant::now();
        let mut timings = WorkerTimings::default();
        let result = self
            .execute_inner(input, cancellation, started, &mut timings)
            .await;
        timings.completed = started.elapsed();
        WorkerObservation { result, timings }
    }
}

#[async_trait]
impl ScriptExecutor for ScriptWorkerClient {
    async fn execute(
        &self,
        input: ScriptInput,
        cancellation: CancellationToken,
    ) -> Result<ScriptOutput, ScriptExecutionError> {
        self.execute_observed(input, cancellation).await.result
    }
}

impl ScriptWorkerClient {
    async fn execute_inner(
        &self,
        input: ScriptInput,
        cancellation: CancellationToken,
        started: Instant,
        timings: &mut WorkerTimings,
    ) -> Result<ScriptOutput, ScriptExecutionError> {
        if cancellation.is_cancelled() {
            return Err(ScriptExecutionError::Canceled);
        }
        let executable = self.executable.as_ref().map_err(Clone::clone)?;
        let encoded = serde_json::to_vec(&WorkerRequest {
            version: SCRIPT_PROTOCOL_VERSION,
            input,
        })
        .map_err(|error| ScriptExecutionError::InvalidInput(error.to_string()))?;
        if encoded.len() > MAX_WORKER_INPUT_BYTES {
            return Err(ScriptExecutionError::ResourceLimit(
                "Worker input is too large".into(),
            ));
        }

        let deadline = tokio::time::Instant::now() + self.timeout;
        let mut command = Command::new(executable);
        let mut child = command
            .arg(SCRIPT_WORKER_ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| ScriptExecutionError::Lifecycle {
                stage: WorkerStage::Startup,
                fault: WorkerFault::Io,
            })?;
        timings.spawned = Some(started.elapsed());
        let mut stage = WorkerStage::Startup;
        enum Outcome {
            Done(Box<Result<ScriptOutput, ScriptExecutionError>>),
            Canceled,
            Timeout,
        }
        let outcome = {
            let operation = async {
                let mut stdout = child.stdout.take().expect("piped stdout");
                let mut ready = [0; 8];
                stdout
                    .read_exact(&mut ready)
                    .await
                    .map_err(|_| WorkerFault::Io)?;
                if &ready != SCRIPT_WORKER_READY {
                    return Err(WorkerFault::Protocol);
                }
                timings.ready = Some(started.elapsed());
                stage = WorkerStage::Input;
                let mut stdin = child.stdin.take().expect("piped stdin");
                stdin
                    .write_all(&encoded)
                    .await
                    .map_err(|_| WorkerFault::Io)?;
                drop(stdin);
                timings.input_sent = Some(started.elapsed());
                stage = WorkerStage::Execution;
                // Bound allocation while reading, not only after the worker exits.
                let mut bytes = Vec::new();
                stdout
                    .take((MAX_WORKER_OUTPUT_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|_| WorkerFault::Io)?;
                timings.output_received = Some(started.elapsed());
                if bytes.len() > MAX_WORKER_OUTPUT_BYTES {
                    return Err(WorkerFault::Limit);
                }
                if !child.wait().await.map_err(|_| WorkerFault::Io)?.success() {
                    return Err(WorkerFault::Exit);
                }
                let response: WorkerResponse =
                    serde_json::from_slice(&bytes).map_err(|_| WorkerFault::Protocol)?;
                if response.version != SCRIPT_PROTOCOL_VERSION {
                    return Err(WorkerFault::Protocol);
                }
                Ok(response.result.map_err(Into::into))
            };
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => Outcome::Canceled,
                result = tokio::time::timeout_at(deadline, operation) => match result {
                    Err(_) => Outcome::Timeout,
                    Ok(Ok(result)) => Outcome::Done(Box::new(result)),
                    Ok(Err(fault)) => Outcome::Done(Box::new(Err(ScriptExecutionError::Lifecycle {stage, fault}))),
                }
            }
        };
        // Explicit termination/reaping for errors; kill_on_drop also covers outer cancellation.
        let _ = child.kill().await;
        let _ = child.wait().await;
        match outcome {
            Outcome::Done(result) => *result,
            Outcome::Canceled => Err(ScriptExecutionError::Canceled),
            Outcome::Timeout => Err(ScriptExecutionError::Lifecycle {
                stage,
                fault: WorkerFault::TimedOut,
            }),
        }
    }
}
