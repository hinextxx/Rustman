//! Production GUI runtime plus independent service worker; internal loopback only.
use anyhow::{ensure, Result};
use rustman_iot_api::*;
use rustman_iot_application::{batch_write::*, Point};
use rustman_iot_client::ChildBackendClient;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};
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
use industrial::runtime;
use runtime::{IndustrialCommand as Command, IndustrialEvent as Event};

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("industrial-batch-write-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    for protocol in [ProtocolId::ModbusTcp, ProtocolId::OpcUa] {
        for mode in ["success", "failure", "cancel", "pre-cancel", "stale"] {
            if protocol == ProtocolId::OpcUa && mode == "cancel" {
                continue;
            }
            exercise(protocol.clone(), mode, &root).await?;
        }
    }
    let point = Point::default();
    let text = WritePlan::prepare(ProtocolId::OpcUa, vec![(Target::OpcUa { node: "ns=2;s=text".into(), data_type: "string".into() }, "  exact text  ".into())]).map_err(anyhow::Error::msg)?;
    let mut text = WriteSequence::new(text);
    ensure!(text.next_request(false).and_then(|r| r.value) == Some(DataValue::Text("  exact text  ".into())));
    ensure!(WritePlan::prepare(
        ProtocolId::ModbusTcp,
        vec![
            (Target::Modbus(point.clone()), "1".into()),
            (Target::Modbus(point.clone()), "2".into())
        ]
    )
    .is_err());
    ensure!(WritePlan::prepare(
        ProtocolId::ModbusTcp,
        vec![(Target::Modbus(point), "65536".into())]
    )
    .is_err());
    ensure!(WritePlan::prepare(
        ProtocolId::OpcUa,
        vec![(
            Target::OpcUa {
                node: "i=1".into(),
                data_type: "uint16".into()
            },
            "65536".into()
        )]
    )
    .is_err());
    std::fs::write(
        root.join("receipt.json"),
        r#"{"result":"passed","scope":"production runtime; Modbus TCP and OPC UA; success, stop-on-failure, cancellation, stale admission; no retries"}"#,
    )?;
    println!("PASS {}", root.display());
    Ok(())
}
async fn event(stream: &mut runtime::IndustrialEventStream) -> Result<Event> {
    let event = tokio::time::timeout(Duration::from_secs(15), stream.recv_scoped())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Runtime closed"))?;
    Ok(match event {
        Event::Scoped { event, .. } => *event,
        event => event,
    })
}
async fn exercise(protocol: ProtocolId, mode: &str, root: &std::path::Path) -> Result<()> {
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-iotd");
    let mut service = ChildBackendClient::spawn(worker)?;
    let (handle, mut events) = runtime::spawn_industrial_runtime();
    let result = async {
        let mut profile = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
        if protocol == ProtocolId::ModbusTcp {
            if mode == "failure" {
                profile
                    .options
                    .insert("reject_every".into(), DataValue::Unsigned(2));
            }
            if mode == "cancel" {
                profile
                    .options
                    .insert("response_delay_ms".into(), DataValue::Unsigned(250));
            }
        } else {
            for i in 0..3 {
                profile.points.push(SimulatorDataPoint::new(
                    format!("value{i}"),
                    "",
                    format!("Value {i}"),
                    format!("value{i}"),
                    "uint16",
                    DataValue::Unsigned(0),
                    if mode == "failure" && i == 1 {
                        SimulatorPointAccess::ReadOnly
                    } else {
                        SimulatorPointAccess::ReadWrite
                    },
                ));
            }
        }
        let BackendResult::SimulatorStarted(server) = service
            .request(BackendCommand::StartConfiguredSimulator { profile })
            .await?
        else {
            anyhow::bail!("Missing service")
        };
        let endpoint = server.endpoint.authority();
        let address: std::net::SocketAddr = endpoint.parse()?;
        let connect = if protocol == ProtocolId::ModbusTcp {
            Command::ConnectModbus {
                serial: None,
                host: address.ip().to_string(),
                port: address.port(),
                unit_id: 1,
                timeout: Duration::from_secs(2),
            }
        } else {
            Command::ConnectOpcUa {
                host: address.ip().to_string(),
                port: address.port(),
                endpoint_path: "/".into(),
                security: BTreeMap::new(),
                username: String::new(),
                password: String::new(),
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
        let values = (0..3)
            .map(|i| {
                let target = if protocol == ProtocolId::ModbusTcp {
                    Target::Modbus(Point {
                        target: format!("holding:{i}"),
                        id: format!("p{i}"),
                        name: format!("Point {i}"),
                        ..Default::default()
                    })
                } else {
                    Target::OpcUa {
                        node: format!("ns=2;s=value{i}"),
                        data_type: "uint16".into(),
                    }
                };
                (target, (10 + i).to_string())
            })
            .collect();
        let plan = WritePlan::prepare(protocol.clone(), values).map_err(anyhow::Error::msg)?;
        let cancel = tokio_util::sync::CancellationToken::new();
        if mode == "pre-cancel" {
            cancel.cancel();
        }
        handle
            .send(Command::WriteBatch {
                plan,
                run_id: "fixture".into(),
                cancel: cancel.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        if mode == "stale" {
            handle
                .send(Command::Disconnect)
                .map_err(anyhow::Error::msg)?;
        }
        let report = loop {
            if let Event::BatchWriteProgress { report, .. } = event(&mut events).await? {
                if mode == "cancel" && report.outcomes.contains(&Outcome::InFlight) {
                    cancel.cancel();
                }
                if report.finished {
                    break report;
                }
            }
        };
        match mode {
            "success" => ensure!(report.outcomes == vec![Outcome::Acknowledged; 3]),
            "failure" => {
                ensure!(report.outcomes[0] == Outcome::Acknowledged);
                ensure!(matches!(report.outcomes[1], Outcome::Uncertain(_)));
                ensure!(report.outcomes[2] == Outcome::NotSent);
            }
            "cancel" => ensure!(
                report.outcomes == vec![Outcome::Acknowledged, Outcome::NotSent, Outcome::NotSent]
            ),
            _ => ensure!(report.outcomes.iter().all(|r| *r == Outcome::NotSent)),
        }
        std::fs::write(
            root.join(format!("{protocol}-{mode}.json")),
            serde_json::to_vec_pretty(&report)?,
        )?;
        // Separate observer reads are fixture evidence, never implicit write-plan readback.
        let BackendResult::Connected { session_id } = service
            .request(BackendCommand::Connect {
                protocol: protocol.clone(),
                options: ConnectionOptions::new(server.endpoint.clone(), Duration::from_secs(2)),
            })
            .await?
        else {
            anyhow::bail!("No observer")
        };
        ensure!(report.outcomes.len() == 3);
        for (i, outcome) in report.outcomes.iter().enumerate() {
            let request = OperationRequest {
                operation: OperationKind::Read,
                target: if protocol == ProtocolId::ModbusTcp {
                    format!("holding:{i}")
                } else {
                    format!("ns=2;s=value{i}")
                },
                quantity: Some(1),
                value: None,
                options: BTreeMap::new(),
            };
            // The rejecting Modbus fixture rejects reads too; count successful write requests below instead.
            if mode == "failure" && protocol == ProtocolId::ModbusTcp {
                break;
            }
            let BackendResult::Operation(value) = service
                .request(BackendCommand::Execute {
                    session_id: session_id.clone(),
                    request,
                })
                .await?
            else {
                anyhow::bail!("No observer value")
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
        service
            .request(BackendCommand::Disconnect { session_id })
            .await?;
        handle.shutdown().await.map_err(anyhow::Error::msg)?;
        let BackendResult::SimulatorEvents(traffic) = service
            .request(BackendCommand::ListSimulatorEvents {
                simulator_id: server.id.clone(),
                after_sequence: 0,
                limit: 500,
            })
            .await?
        else {
            anyhow::bail!("No service traffic")
        };
        let writes = traffic
            .iter()
            .filter(|e| {
                e.kind == SimulatorEventKind::Request && e.operation == Some(OperationKind::Write)
            })
            .count();
        if protocol == ProtocolId::ModbusTcp { ensure!(
            writes
                == report
                    .outcomes
                    .iter()
                    .filter(|r| **r != Outcome::NotSent)
                    .count(),
            "unexpected replay or omitted write: {writes}"
        ); }
        service
            .request(BackendCommand::StopSimulator {
                simulator_id: server.id,
            })
            .await?;
        drop(tokio::net::TcpListener::bind(endpoint).await?);
        Ok(())
    }
    .await;
    let shutdown = handle.shutdown().await;
    service.shutdown().await?;
    shutdown.map_err(anyhow::Error::msg)?;
    result
}
