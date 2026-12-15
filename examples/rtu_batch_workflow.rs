//! Guarded RTU batches through the production GUI runtime and owned socat PTYs.
use anyhow::{Result, ensure};
use rustman_iot_api::*;
use rustman_iot_application::{Point, batch_write::*};
use rustman_iot_client::ChildBackendClient;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
#[allow(dead_code)]
#[path = "../src/gui/installation.rs"]
pub mod installation;
mod gui {
    pub use crate::installation;
}
#[allow(dead_code)]
#[path = "../src/gui/industrial"]
mod industrial {
    pub mod runtime;
}
use industrial::runtime::{self, IndustrialCommand as Command, IndustrialEvent as Event};
struct OwnedPair(std::process::Child);
impl Drop for OwnedPair {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("rtu-batch-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    for mode in [
        "success",
        "failure",
        "cancel",
        "pre-cancel",
        "stale",
        "timeout",
    ] {
        exercise(mode, &root).await?;
    }
    println!(
        "PASS RTU batch success, failure/uncertainty, stop remaining, stale/pre-cancel, explicit readback, no retries and PTY release: {}",
        root.display()
    );
    Ok(())
}
async fn event(events: &mut runtime::IndustrialEventStream) -> Result<Event> {
    let event = tokio::time::timeout(Duration::from_secs(12), events.recv_scoped())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Runtime closed"))?;
    Ok(match event {
        Event::Scoped { event, .. } => *event,
        event => event,
    })
}
async fn exercise(mode: &str, root: &Path) -> Result<()> {
    let dir = root.join(mode);
    std::fs::create_dir(&dir)?;
    let client = dir.join("client.pty");
    let server = dir.join("service.pty");
    let log = std::fs::File::create(dir.join("socat.log"))?;
    let _pair = OwnedPair(
        std::process::Command::new(
            std::env::var("RUSTMAN_SOCAT").unwrap_or_else(|_| "/opt/homebrew/bin/socat".into()),
        )
        .args([
            "-d",
            "-d",
            &format!("pty,raw,echo=0,link={}", client.display()),
            &format!("pty,raw,echo=0,link={}", server.display()),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .spawn()?,
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while !client.exists() || !server.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    let serial = |path: &Path| {
        SerialSettings::from_options(&BTreeMap::from([
            ("device".into(), path.display().to_string()),
            ("virtual_port".into(), "true".into()),
            ("parity".into(), "None".into()),
        ]))
        .map_err(anyhow::Error::msg)
    };
    let service_settings = serial(&server)?;
    let client_settings = serial(&client)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-iotd");
    let mut backend = ChildBackendClient::spawn(&worker)?;
    let (handle, mut events) = runtime::spawn_industrial_runtime();
    let result = async {
        let mut profile = SimulatorProfile::new(ProtocolId::ModbusRtu, &service_settings.device);
        profile.options = service_settings
            .options()
            .into_iter()
            .map(|(key, value)| (key, DataValue::Text(value)))
            .collect();
        if mode == "failure" {
            profile
                .options
                .insert("reject_every".into(), DataValue::Unsigned(2));
        }
        if matches!(mode, "cancel" | "timeout") {
            profile.options.insert(
                "response_delay_ms".into(),
                DataValue::Unsigned(if mode == "timeout" { 800 } else { 250 }),
            );
        }
        let BackendResult::SimulatorStarted(server) = backend
            .request(BackendCommand::StartConfiguredSimulator {
                profile: profile.clone(),
            })
            .await?
        else {
            anyhow::bail!("No simulator");
        };
        handle
            .send(Command::ConnectModbus {
                serial: Some(client_settings.clone()),
                host: String::new(),
                port: 0,
                unit_id: 1,
                timeout: Duration::from_millis(if mode == "timeout" { 200 } else { 2000 }),
            })
            .map_err(anyhow::Error::msg)?;
        loop {
            match event(&mut events).await? {
                Event::ConnectionChanged {
                    connected: true, ..
                } => break,
                Event::Error { message } => anyhow::bail!(message),
                _ => {}
            }
        }
        let plan = WritePlan::prepare(
            ProtocolId::ModbusRtu,
            (0..3)
                .map(|i| {
                    (
                        Target::Modbus(Point {
                            target: format!("holding:{i}"),
                            id: format!("p{i}"),
                            name: format!("Point {i}"),
                            ..Default::default()
                        }),
                        (10 + i).to_string(),
                    )
                })
                .collect(),
        )
        .map_err(anyhow::Error::msg)?;
        let cancel = tokio_util::sync::CancellationToken::new();
        if mode == "pre-cancel" {
            cancel.cancel();
        }
        handle
            .send(Command::WriteBatch {
                plan,
                run_id: mode.into(),
                cancel: cancel.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        if mode == "stale" {
            handle
                .send(Command::Disconnect)
                .map_err(anyhow::Error::msg)?;
        }
        let report = loop {
            match event(&mut events).await? {
                Event::BatchWriteProgress { report, .. } => {
                    if mode == "cancel" && report.outcomes.contains(&Outcome::InFlight) {
                        cancel.cancel();
                    }
                    if report.finished {
                        break report;
                    }
                }
                Event::Error { message } => anyhow::bail!(message),
                _ => {}
            }
        };
        match mode {
            "success" => ensure!(report.outcomes == vec![Outcome::Acknowledged; 3]),
            "cancel" => ensure!(
                report.outcomes == vec![Outcome::Acknowledged, Outcome::NotSent, Outcome::NotSent]
            ),
            "failure" => ensure!(
                report.outcomes[0] == Outcome::Acknowledged
                    && matches!(report.outcomes[1], Outcome::Uncertain(_))
                    && report.outcomes[2] == Outcome::NotSent
            ),
            "timeout" => ensure!(
                matches!(report.outcomes[0], Outcome::Uncertain(_))
                    && report.outcomes[1..] == [Outcome::NotSent, Outcome::NotSent]
            ),
            _ => ensure!(report.outcomes.iter().all(|v| *v == Outcome::NotSent)),
        }
        std::fs::write(dir.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
        handle.shutdown().await.map_err(anyhow::Error::msg)?;
        if mode == "timeout" {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let mut endpoint = Endpoint::new("", 0);
        endpoint.options = client_settings.options();
        let BackendResult::Connected { session_id } = backend
            .request(BackendCommand::Connect {
                protocol: ProtocolId::ModbusRtu,
                options: ConnectionOptions::new(endpoint, Duration::from_secs(2)),
            })
            .await?
        else {
            anyhow::bail!("Port was not released to explicit observer");
        };
        if !matches!(mode, "failure" | "timeout") {
            ensure!(report.outcomes.len() == 3);
            for (i, outcome) in report.outcomes.iter().enumerate() {
                let BackendResult::Operation(value) = backend
                    .request(BackendCommand::Execute {
                        session_id: session_id.clone(),
                        request: OperationRequest {
                            operation: OperationKind::Read,
                            target: format!("holding:{i}"),
                            quantity: Some(1),
                            value: None,
                            options: BTreeMap::new(),
                        },
                    })
                    .await?
                else {
                    anyhow::bail!("No readback");
                };
                let expected = if *outcome == Outcome::Acknowledged {
                    (10 + i) as u64
                } else {
                    0
                };
                ensure!(rustman_iot_application::read_back_matches(
                    &DataValue::Unsigned(expected),
                    &value.value
                ));
            }
        }
        backend
            .request(BackendCommand::Disconnect { session_id })
            .await?;
        let BackendResult::SimulatorEvents(traffic) = backend
            .request(BackendCommand::ListSimulatorEvents {
                simulator_id: server.id.clone(),
                after_sequence: 0,
                limit: 500,
            })
            .await?
        else {
            anyhow::bail!("No traffic");
        };
        let writes = traffic
            .iter()
            .filter(|e| {
                e.kind == SimulatorEventKind::Request && e.operation == Some(OperationKind::Write)
            })
            .count();
        ensure!(
            writes
                == report
                    .outcomes
                    .iter()
                    .filter(|r| **r != Outcome::NotSent)
                    .count(),
            "Unexpected write/retry count: {writes}"
        );
        backend
            .request(BackendCommand::StopSimulator {
                simulator_id: server.id,
            })
            .await?;
        let BackendResult::SimulatorStarted(restarted) = backend
            .request(BackendCommand::StartConfiguredSimulator { profile })
            .await?
        else {
            anyhow::bail!("Service PTY was not released");
        };
        backend
            .request(BackendCommand::StopSimulator {
                simulator_id: restarted.id,
            })
            .await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let shutdown = handle.shutdown().await;
    backend.shutdown().await?;
    shutdown.map_err(anyhow::Error::msg)?;
    result.map_err(|e| e.context(format!("RTU mode {mode}")))
}
