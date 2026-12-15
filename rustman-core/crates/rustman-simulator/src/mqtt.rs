use std::net::SocketAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use rustman_simulator_api::{
    MqttServerConfig, SimulatorEndpoint, SimulatorError, TrafficDirection,
};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_STARTUP_MESSAGE_BYTES: u64 = 4 * 1024;

#[derive(Deserialize)]
struct WorkerReady {
    status: String,
    bound_address: SocketAddr,
}

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: MqttServerConfig,
    worker_executable: &Path,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    let reservation = TcpListener::bind(bind)
        .await
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let bound_address = reservation
        .local_addr()
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    drop(reservation);

    let mut command = worker_command(worker_executable, bound_address);
    let mut child = command.spawn().map_err(|error| {
        SimulatorError::Runtime(format!("Unable to start MQTT worker: {error}"))
    })?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| SimulatorError::Runtime("MQTT configuration pipe unavailable".into()))?;
    let bytes =
        zeroize::Zeroizing::new(serde_json::to_vec(&config).map_err(|_| {
            SimulatorError::InvalidConfiguration("Invalid MQTT configuration".into())
        })?);
    tokio::time::timeout(STARTUP_TIMEOUT, input.write_all(&bytes))
        .await
        .map_err(|_| SimulatorError::Runtime("MQTT configuration delivery timed out".into()))?
        .map_err(|_| SimulatorError::Runtime("MQTT configuration delivery failed".into()))?;
    drop(input);
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| SimulatorError::Runtime("MQTT worker stdout is unavailable".into()))?;
    let mut reader = BufReader::new(stdout.take(MAX_STARTUP_MESSAGE_BYTES));
    let mut startup_message = String::new();
    let read_result =
        tokio::time::timeout(STARTUP_TIMEOUT, reader.read_line(&mut startup_message)).await;
    drop(reader);

    let ready = match read_result {
        Ok(Ok(0)) => {
            return terminate_with_error(
                child,
                SimulatorError::Runtime("MQTT worker exited before reporting readiness".into()),
            )
            .await;
        }
        Ok(Ok(_)) => serde_json::from_str::<WorkerReady>(startup_message.trim()).map_err(|error| {
            SimulatorError::Runtime(format!("Invalid MQTT worker startup response: {error}"))
        }),
        Ok(Err(error)) => Err(SimulatorError::Runtime(format!(
            "Unable to read MQTT worker startup response: {error}"
        ))),
        Err(_) => Err(SimulatorError::Runtime(
            "MQTT worker readiness timed out".into(),
        )),
    };
    let ready = match ready {
        Ok(ready) if ready.status == "ready" && ready.bound_address == bound_address => ready,
        Ok(_) => {
            return terminate_with_error(
                child,
                SimulatorError::Runtime("MQTT worker reported an unexpected endpoint".into()),
            )
            .await;
        }
        Err(error) => return terminate_with_error(child, error).await,
    };

    telemetry.record(
        TrafficDirection::System,
        format!("MQTT broker ready at {}", ready.bound_address),
    );
    Ok(ServerProcess::child(
        bound_address,
        vec![SimulatorEndpoint {
            name: "MQTT broker".into(),
            uri: format!(
                "{}://{bound_address}{}",
                match (config.tls.is_some(), config.transport) {
                    (true, rustman_simulator_api::MqttServerTransport::Tcp) => "mqtts",
                    (false, rustman_simulator_api::MqttServerTransport::Tcp) => "mqtt",
                    (true, _) => "wss",
                    (false, _) => "ws",
                },
                if config.transport == rustman_simulator_api::MqttServerTransport::Websocket {
                    "/mqtt"
                } else {
                    ""
                }
            ),
        }],
        child,
    ))
}

fn worker_command(executable: &Path, address: SocketAddr) -> Command {
    let mut command = Command::new(executable);
    // Authenticated profiles travel over stdin, never the process argument list.
    command
        .arg("__mqtt-worker")
        .arg("--bind")
        .arg(address.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn terminate_with_error<T>(
    mut child: Child,
    error: SimulatorError,
) -> Result<T, SimulatorError> {
    let _ = child.start_kill();
    let _ = child.wait().await;
    Err(error)
}
