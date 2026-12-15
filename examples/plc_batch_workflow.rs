//! Narrow FINS/MC word batches over existing adapters and unchanged simulators.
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
struct Proxy(tokio::task::JoinHandle<()>);
impl Drop for Proxy {
    fn drop(&mut self) {
        self.0.abort();
    }
}
async fn delayed_proxy(target: std::net::SocketAddr) -> Result<(std::net::SocketAddr, Proxy)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(async move {
        let result = async {
            let (client, _) = listener.accept().await?;
            let server = tokio::net::TcpStream::connect(target).await?;
            let (mut cr, mut cw) = client.into_split();
            let (mut sr, mut sw) = server.into_split();
            let request = tokio::io::copy(&mut cr, &mut sw);
            let response = async {
                let mut bytes = [0; 16384];
                loop {
                    let n = sr.read(&mut bytes).await?;
                    if n == 0 {
                        return Ok::<_, std::io::Error>(());
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    cw.write_all(&bytes[..n]).await?;
                }
            };
            tokio::select! { r = request => { r?; }, r = response => { r?; } }
            Ok::<_, std::io::Error>(())
        }
        .await;
        if let Err(error) = result {
            eprintln!("Owned delay proxy closed: {error}");
        }
    });
    Ok((address, Proxy(task)))
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("plc-batch-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    for (protocol, frame) in [
        (ProtocolId::OmronFins, "fins"),
        (ProtocolId::MitsubishiMc, "3E"),
        (ProtocolId::MitsubishiMc, "4E"),
    ] {
        for mode in ["success", "failure", "cancel", "pre-cancel", "stale"] {
            exercise(protocol.clone(), frame, mode, &root).await?;
        }
        for target in ["D01", "D65536", "dm:100:uint16", "D100.0", "M0"] {
            ensure!(
                WritePlan::prepare(
                    protocol.clone(),
                    vec![(
                        Target::PlcWord(Point {
                            target: target.into(),
                            ..Default::default()
                        }),
                        "1".into()
                    )]
                )
                .is_err()
            );
        }
        for (kind, value) in [("uint16", "65536"), ("int16", "-32769"), ("uint32", "1")] {
            ensure!(
                WritePlan::prepare(
                    protocol.clone(),
                    vec![(
                        Target::PlcWord(Point {
                            target: "D100".into(),
                            data_type: kind.into(),
                            ..Default::default()
                        }),
                        value.into()
                    )]
                )
                .is_err()
            );
        }
        let target = Target::PlcWord(Point {
            target: "D100".into(),
            ..Default::default()
        });
        ensure!(
            WritePlan::prepare(
                protocol,
                vec![(target.clone(), "1".into()), (target, "2".into())]
            )
            .is_err()
        );
    }
    println!(
        "PASS narrow FINS and MC 3E/4E word batches: ordered success, partial failure, stop/drain, stale/pre-cancel, readback, no retries, bound ports released: {}",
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
async fn exercise(protocol: ProtocolId, frame: &str, mode: &str, root: &Path) -> Result<()> {
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-iotd");
    let mut backend = ChildBackendClient::spawn(&worker)?;
    let (handle, mut events) = runtime::spawn_industrial_runtime();
    let result = async {
        let mut profile = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
        for i in 0..3 {
            profile.points.push(SimulatorDataPoint::new(
                i.to_string(),
                "",
                format!("Point {i}"),
                format!("D{}", 100 + i),
                if i == 1 { "int16" } else { "uint16" },
                if i == 1 {
                    DataValue::Signed(0)
                } else {
                    DataValue::Unsigned(0)
                },
                if mode == "failure" && i == 1 {
                    SimulatorPointAccess::ReadOnly
                } else {
                    SimulatorPointAccess::ReadWrite
                },
            ));
        }
        let BackendResult::SimulatorStarted(server) = backend
            .request(BackendCommand::StartConfiguredSimulator { profile })
            .await?
        else {
            anyhow::bail!("No service");
        };
        let server_address = server.endpoint.authority().parse()?;
        let (address, _proxy) = if mode == "cancel" {
            let (a, p) = delayed_proxy(server_address).await?;
            (a, Some(p))
        } else {
            (server_address, None)
        };
        let connect = if protocol == ProtocolId::OmronFins {
            Command::ConnectOmronFins {
                host: address.ip().to_string(),
                port: address.port(),
                source_node: 11,
                destination_node: 1,
                unit: 0,
                word_order: "ABCD".into(),
                timeout: Duration::from_secs(2),
            }
        } else {
            Command::ConnectMitsubishiMc {
                host: address.ip().to_string(),
                port: address.port(),
                plc_profile: if frame == "4E" { "qnu-4e" } else { "qnu-3e" }.into(),
                frame: frame.into(),
                network: 0,
                station: 255,
                module_io: 0x03ff,
                multidrop: 0,
                timeout: Duration::from_secs(2),
            }
        };
        handle.send(connect).map_err(anyhow::Error::msg)?;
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
            protocol.clone(),
            (0..3)
                .map(|i| {
                    (
                        Target::PlcWord(Point {
                            target: format!("D{}", 100 + i),
                            name: format!("Point {i}"),
                            data_type: if i == 1 { "int16" } else { "uint16" }.into(),
                            ..Default::default()
                        }),
                        if i == 1 {
                            "-101".into()
                        } else {
                            (100 + i).to_string()
                        },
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
            "failure" => ensure!(
                report.outcomes[0] == Outcome::Acknowledged
                    && matches!(report.outcomes[1], Outcome::Uncertain(_))
                    && report.outcomes[2] == Outcome::NotSent
            ),
            "cancel" => ensure!(
                report.outcomes == vec![Outcome::Acknowledged, Outcome::NotSent, Outcome::NotSent]
            ),
            _ => ensure!(report.outcomes.iter().all(|r| *r == Outcome::NotSent)),
        }
        std::fs::write(
            root.join(format!("{frame}-{mode}.json")),
            serde_json::to_vec_pretty(&report)?,
        )?;
        handle.shutdown().await.map_err(anyhow::Error::msg)?;
        let BackendResult::Connected { session_id } = backend
            .request(BackendCommand::Connect {
                protocol: protocol.clone(),
                options: ConnectionOptions::new(server.endpoint.clone(), Duration::from_secs(2)),
            })
            .await?
        else {
            anyhow::bail!("No observer");
        };
        ensure!(report.outcomes.len() == 3);
        for (i, outcome) in report.outcomes.iter().enumerate() {
            let BackendResult::Operation(value) = backend
                .request(BackendCommand::Execute {
                    session_id: session_id.clone(),
                    request: OperationRequest {
                        operation: OperationKind::Read,
                        target: format!("D{}", 100 + i),
                        quantity: Some(1),
                        value: None,
                        options: BTreeMap::from([(
                            "data_type".into(),
                            DataValue::Text(if i == 1 { "int16" } else { "uint16" }.into()),
                        )]),
                    },
                })
                .await?
            else {
                anyhow::bail!("No readback");
            };
            let expected = if *outcome == Outcome::Acknowledged {
                if i == 1 {
                    DataValue::Signed(-101)
                } else {
                    DataValue::Unsigned((100 + i) as u64)
                }
            } else if i == 1 {
                DataValue::Signed(0)
            } else {
                DataValue::Unsigned(0)
            };
            ensure!(
                rustman_iot_application::read_back_matches(&expected, &value.value),
                "Readback mismatch: {:?}",
                value.value
            );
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
            "Unexpected retry/write count: {writes}"
        );
        backend
            .request(BackendCommand::StopSimulator {
                simulator_id: server.id,
            })
            .await?;
        drop(tokio::net::TcpListener::bind(server_address).await?);
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let stopped = handle.shutdown().await;
    backend.shutdown().await?;
    stopped.map_err(anyhow::Error::msg)?;
    result.map_err(|error| error.context(format!("{protocol:?} {frame} {mode}")))
}
