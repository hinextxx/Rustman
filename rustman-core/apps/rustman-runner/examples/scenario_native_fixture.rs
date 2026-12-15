//! Disposable inputs and independent real services for native acceptance only.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::*,
        runner_rules::{Assertion, StepRules},
        scenario::*,
        RunProfileId, StepId,
    },
    installation::NativeInstallationRepository,
    runner::RunOptions,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_iot_api::*;
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_WORKSPACE")?);
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    if !root.join(".rustman-dev-native").is_file() || root.join("rustman.db").exists() {
        return Err("Expected a fresh marked native acceptance workspace".into());
    }
    let services = rustman_runner_host::local_fixtures();
    let http = services
        .start(rustman_simulator_api::SimulatorProfile::loopback(
            rustman_simulator_api::SimulatorKind::Http,
        ))
        .await?;
    let tcp = services
        .start(rustman_simulator_api::SimulatorProfile::loopback(
            rustman_simulator_api::SimulatorKind::Tcp,
        ))
        .await?;
    let mut industrial = ChildBackendClient::spawn(target.join("debug/rustman-iotd"))?;
    let mut service = SimulatorProfile::new(ProtocolId::ModbusTcp, "127.0.0.1:0");
    let mut device = SimulatorDevice::new("1", "Unit 1");
    device
        .options
        .insert("unit_id".into(), DataValue::Unsigned(1));
    service.devices.push(device);
    service.points.push(SimulatorDataPoint::new(
        "sample",
        "1",
        "Sample",
        "holding:0",
        "uint16",
        DataValue::Unsigned(42),
        SimulatorPointAccess::ReadWrite,
    ));
    let BackendResult::SimulatorStarted(info) = industrial
        .request(BackendCommand::StartConfiguredSimulator { profile: service })
        .await?
    else {
        return Err("Missing simulator".into());
    };
    let owner = TursoStorageClient::connect(
        &target.join("debug/rustman-storaged"),
        &root.join("rustman.db"),
        StorageLimits::default(),
    )
    .await?;
    let mut ws =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Scenario native acceptance".into())
            .await?;
    NativeInstallationRepository::new(Arc::new(owner.clone()))
        .create(ws.workspace_id())
        .await?;
    let collection = ws
        .create_collection(None, "Scenario acceptance".into())
        .await?
        .value
        .id;
    let mut requests = vec![];
    for (name, protocol) in [
        (
            "HTTP echo",
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://{}/echo", http.bound_address),
                ..Default::default()
            }),
        ),
        (
            "TCP framed echo",
            ProtocolDefinition::Tcp(SocketDraft {
                address: tcp.bound_address.to_string(),
                payload: "native\n".into(),
                ..Default::default()
            }),
        ),
        (
            "HTTP delayed",
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://{}/delay/10000", http.bound_address),
                ..Default::default()
            }),
        ),
    ] {
        let id = ws
            .create_definition(RequestDefinition::new(name, protocol))
            .await?;
        ws.save_request(id, Some(collection)).await?;
        requests.push(id);
    }
    let endpoint: std::net::SocketAddr = info.endpoint.authority().parse()?;
    let input = IndustrialDefinition {
        host: endpoint.ip().to_string(),
        port: endpoint.port(),
        ..Default::default()
    };
    let step = |name: &str, source, action, rules| ScenarioStep {
        id: StepId::new(),
        name: name.into(),
        source,
        action,
        bindings: vec![],
        rules: StepRules {
            assertions: rules,
            extractors: vec![],
        },
    };
    let mut revision = None;
    let mixed = vec![
        step(
            "HTTP response",
            ScenarioSource::SavedRequest(requests[0]),
            StepAction::Request,
            vec![Assertion::Status { code: 200 }],
        ),
        step(
            "TCP first frame",
            ScenarioSource::SavedRequest(requests[1]),
            StepAction::TcpExchange {
                reply: ReplyBoundary::Delimiter {
                    bytes: vec![10],
                    max_bytes: 65536,
                },
            },
            vec![],
        ),
        step(
            "Modbus read",
            ScenarioSource::ModbusRead(input.clone()),
            StepAction::IndustrialRead,
            vec![Assertion::Equals {
                pointer: "/value/0".into(),
                value: 42.into(),
            }],
        ),
    ];
    for (name, steps, iterations) in [
        ("1 Mixed HTTP TCP Modbus", mixed, 2),
        (
            "2 Confirmed Modbus write",
            vec![step(
                "Write then readback",
                ScenarioSource::ModbusRead(input),
                StepAction::ModbusWriteReadback {
                    value: "[43]".into(),
                },
                vec![Assertion::Equals {
                    pointer: "/value/0".into(),
                    value: 43.into(),
                }],
            )],
            1,
        ),
        (
            "3 Stop delayed HTTP",
            vec![step(
                "Wait for HTTP",
                ScenarioSource::SavedRequest(requests[2]),
                StepAction::Request,
                vec![],
            )],
            1,
        ),
    ] {
        let profile = ScenarioProfile {
            version: 1,
            id: RunProfileId::new(),
            name: name.into(),
            collection,
            environment: None,
            options: RunOptions {
                iterations,
                timeout_ms: 15000,
                stop_on_failure: true,
                ..Default::default()
            },
            steps,
        };
        revision = ws.save_scenario(profile, revision, None).await?.revision;
    }
    owner.close().await;
    println!(
        "READY: workspace {}, HTTP {}, TCP {}, Modbus {}; create {}/finish to close",
        ws.workspace_id(),
        http.bound_address,
        tcp.bound_address,
        endpoint,
        root.display()
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2400);
    while !root.join("finish").exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let events = industrial
        .request(BackendCommand::ListSimulatorEvents {
            simulator_id: info.id,
            after_sequence: 0,
            limit: 100,
        })
        .await?;
    tokio::fs::write(
        root.join("service-events.json"),
        serde_json::to_vec_pretty(&events)?,
    )
    .await?;
    industrial.shutdown().await?;
    services.shutdown().await?;
    println!("CLOSED: native acceptance service owners acknowledged shutdown");
    Ok(())
}
