//! Finite typed daemon agent workflow with an independently configured upstream client.
use async_snmp::{Auth, Client, Retry, UdpTransport, Value};
use rustman_iot_api::{
    snmp::service::{SnmpAgentDefinition, SnmpAgentPoint, SnmpAgentStart, SnmpAgentValue},
    BackendCommand, BackendFailureKind, BackendResult, SimulatorInfo,
};
use rustman_iot_client::{ChildBackendClient, ClientError};
use std::{path::PathBuf, time::Duration};
use tokio::{net::UdpSocket, time::timeout};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const COMMUNITY: &str = "rustman-agent-process-fixture";
const ROOT: &str = "1.3.6.1.4.1.99999";

async fn start(client: &mut ChildBackendClient, config: SnmpAgentStart) -> Result<SimulatorInfo> {
    let command = BackendCommand::StartSnmpAgent { config };
    assert!(!format!("{command:?}").contains(COMMUNITY));
    let BackendResult::SimulatorStarted(info) = client.request(command).await? else {
        return Err("Expected independent SNMP agent".into());
    };
    assert!(info.endpoint.options.is_empty());
    Ok(info)
}

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(20), workflow()).await?
}

#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn workflow() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?;
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped evidence required".into());
    }
    let output = root.join(format!("snmp-agent-process-{}", std::process::id()));
    std::fs::create_dir(&output)?;
    let config = SnmpAgentStart {
        definition: SnmpAgentDefinition {
            bind: "127.0.0.1:0".parse()?,
            subtree: ROOT.into(),
            points: vec![SnmpAgentPoint {
                oid: format!("{ROOT}.1.0"),
                name: "Counter".into(),
                value: SnmpAgentValue::Counter64(u64::MAX),
            }],
        },
        community: COMMUNITY.into(),
        allow_network: false,
    };
    let mut backend = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
    let mut invalid = config.clone();
    invalid.definition.bind = "0.0.0.0:0".parse()?;
    assert!(matches!(
        backend
            .request(BackendCommand::StartSnmpAgent { config: invalid })
            .await,
        Err(ClientError::Backend {
            kind: BackendFailureKind::InvalidRequest,
            ..
        })
    ));
    let agent = start(&mut backend, config.clone()).await?;
    let address = agent.endpoint.authority().parse()?;
    let transport = UdpTransport::builder().bind("127.0.0.1:0").build().await?;
    let control = transport.control();
    let client_address = transport.local_addr();
    let client = Client::builder(address, Auth::v2c(COMMUNITY))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(300))
        .build_with(&transport)
        .await?;
    let oid = config.definition.points[0].oid.parse()?;
    assert_eq!(
        client.get(&oid).await?.single().unwrap().value,
        Value::Counter64(u64::MAX)
    );
    assert!(client.set(&oid, Value::Counter64(0)).await.is_err());
    assert_eq!(
        backend
            .request(BackendCommand::UpdateSnmpAgentValue {
                simulator_id: agent.id.clone(),
                oid: oid.to_string(),
                value: SnmpAgentValue::Counter64(u64::MAX - 7),
            })
            .await?,
        BackendResult::SnmpAgentValueUpdated
    );
    assert_eq!(
        client.get(&oid).await?.single().unwrap().value,
        Value::Counter64(u64::MAX - 7)
    );
    assert!(backend
        .request(BackendCommand::UpdateSnmpAgentValue {
            simulator_id: agent.id.clone(),
            oid: oid.to_string(),
            value: SnmpAgentValue::Integer(1),
        })
        .await
        .is_err());
    let BackendResult::SnmpAgentPoints(points) = backend
        .request(BackendCommand::GetSnmpAgentPoints {
            simulator_id: agent.id.clone(),
        })
        .await?
    else {
        return Err("Expected local runtime table".into());
    };
    assert_eq!(points[0].value, SnmpAgentValue::Counter64(u64::MAX - 7));
    let BackendResult::Simulators(services) =
        backend.request(BackendCommand::ListSimulators).await?
    else {
        return Err("Expected service inventory".into());
    };
    assert_eq!(services, vec![agent.clone()]);
    assert!(!serde_json::to_string(&services)?.contains(COMMUNITY));
    assert_eq!(
        backend
            .request(BackendCommand::StopSimulator {
                simulator_id: agent.id.clone()
            })
            .await?,
        BackendResult::SimulatorStopped
    );
    drop(UdpSocket::bind(address).await?);
    assert!(backend
        .request(BackendCommand::GetSnmpAgentPoints {
            simulator_id: agent.id.clone()
        })
        .await
        .is_err());

    let mut restart = config.clone();
    restart.definition.bind = address;
    let fresh = start(&mut backend, restart).await?;
    assert_ne!(fresh.id, agent.id);
    assert!(backend
        .request(BackendCommand::UpdateSnmpAgentValue {
            simulator_id: agent.id,
            oid: oid.to_string(),
            value: SnmpAgentValue::Counter64(0),
        })
        .await
        .is_err());
    assert_eq!(
        client.get(&oid).await?.single().unwrap().value,
        Value::Counter64(u64::MAX)
    );
    let mut addresses = vec![address];
    for _ in 1..8 {
        addresses.push(
            start(&mut backend, config.clone())
                .await?
                .endpoint
                .authority()
                .parse()?,
        );
    }
    assert!(matches!(
        backend
            .request(BackendCommand::StartSnmpAgent { config })
            .await,
        Err(ClientError::Backend {
            kind: BackendFailureKind::InvalidRequest,
            ..
        })
    ));
    backend.shutdown().await?;
    for address in addresses {
        drop(UdpSocket::bind(address).await?);
    }
    drop(client);
    drop(transport);
    control.shutdown().await;
    drop(control);
    drop(UdpSocket::bind(client_address).await?);
    std::fs::write(
        output.join("runtime-points.json"),
        serde_json::to_vec_pretty(&points)?,
    )?;
    std::fs::write(output.join("result.txt"),"PASS: typed independent SNMP agent daemon start/list/update/stop, exact external-client reads, protected SET, credential-safe summaries, rejected exposure/type change, fresh generation on restart, stale command rejection, eight-service budget, EOF shutdown and all sockets released. Internal loopback only; no device qualification.\n")?;
    println!("{}", output.display());
    Ok(())
}
