//! Actual service GUI owner, independent client process and real inactive Turso restart.
use anyhow::{ensure, Context, Result};
use rustman_application::{
    documents::DocumentKey,
    records::{RecordMutation, RecordStore},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_iot_api::{
    snmp::{
        service::{SnmpAgentStart, SnmpAgentValue},
        SnmpCommand, SnmpConnection, SnmpReply,
    },
    BackendCommand, BackendResult, DataValue, ProtocolId,
};
use rustman_iot_application::{snmp_service as policy, snmp_value as values};
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, time::Duration};
use tokio::{net::UdpSocket, time::timeout};
use tokio_util::sync::CancellationToken;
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
    pub mod snmp_service;
    pub mod snmp_receiver;
    pub mod snmp_sender;
}
#[path = "snmp_service_workflow/notifications.rs"]
mod notifications;
use industrial::snmp_service::{self, Command, Event, Outcome, Request};
const COMMUNITY: &str = "rustman-service-workspace-fixture";

async fn next(events: &mut tokio::sync::mpsc::Receiver<Event>, id: &str) -> Result<Event> {
    let event = timeout(Duration::from_secs(10), events.recv())
        .await?
        .context("Service owner closed")?;
    ensure!(event.id == id, "Service generation attribution changed");
    Ok(event)
}
#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(45), workflow()).await?
}
async fn workflow() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?;
    ensure!(root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?));
    let output = root.join(format!("snmp-service-workspace-{}", std::process::id()));
    std::fs::create_dir(&output)?;
    let mut definition = policy::empty_agent();
    definition.bind = "127.0.0.1:0".parse()?;
    definition = policy::add_agent_point(&definition).map_err(anyhow::Error::msg)?;
    let oid = definition.points[0].oid.clone();
    definition = policy::edit_agent_point(&definition, &oid, "seed", &u64::MAX.to_string())
        .map_err(anyhow::Error::msg)?;
    let changed_kind = policy::edit_agent_point(&definition, &oid, "kind", "Integer")
        .map_err(anyhow::Error::msg)?;
    ensure!(changed_kind.points[0].value == SnmpAgentValue::Integer(0));
    ensure!(definition.points[0].value == SnmpAgentValue::Counter64(u64::MAX));
    ensure!(
        values::parse_value("OctetString", "[0,255,128]").map_err(anyhow::Error::msg)?
            == SnmpAgentValue::OctetString(vec![0, 255, 128])
    );
    let key = DocumentKey::new("snmp-inactive-agent", "acceptance")?;
    let encoded = serde_json::to_string(&definition)?;
    ensure!(
        !encoded.contains(COMMUNITY)
            && !encoded.contains("community")
            && !encoded.contains("allow_network")
    );
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = output.join("definitions.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = storage
        .commit(&[RecordMutation {
            key: key.clone(),
            expected_revision: None,
            value: Some(encoded.clone()),
        }])
        .await;
    storage.close().await;
    result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = storage.read(std::slice::from_ref(&key)).await;
    storage.close().await;
    let records = result?;
    let text = records[0]
        .as_ref()
        .and_then(|record| record.value.as_ref())
        .context("Saved agent missing")?;
    ensure!(text == &encoded);
    let restored = serde_json::from_str(text)?;
    ensure!(definition == restored);

    let (owner, mut events) = snmp_service::spawn();
    let mut client = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
    let result = async {
        ensure!(
            timeout(Duration::from_millis(100), events.recv())
                .await
                .is_err(),
            "Restoration must not start a listener"
        );
        let config = SnmpAgentStart {
            definition: restored,
            community: COMMUNITY.into(),
            allow_network: false,
        };
        let canceled = CancellationToken::new();
        canceled.cancel();
        owner
            .send(Request {
                id: "before-start".into(),
                command: Command::Start(config.clone()),
                cancel: canceled,
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(next(&mut events, "before-start").await?.result.is_err());
        owner
            .send(Request {
                id: "start".into(),
                command: Command::Start(config.clone()),
                cancel: CancellationToken::new(),
            })
            .map_err(anyhow::Error::msg)?;
        let Outcome::Running { info, points } = next(&mut events, "start")
            .await?
            .result
            .map_err(anyhow::Error::msg)?
        else {
            anyhow::bail!("Agent not running")
        };
        ensure!(points == definition.points);
        let address: std::net::SocketAddr = info.endpoint.authority().parse()?;
        let connection = SnmpConnection {
            host: "127.0.0.1".into(),
            port: info.endpoint.port,
            community: COMMUNITY.into(),
            timeout_ms: 300,
        };
        let BackendResult::Connected { session_id } = client
            .request(BackendCommand::Connect {
                protocol: ProtocolId::Snmp,
                options: connection.options().map_err(anyhow::Error::msg)?,
            })
            .await?
        else {
            anyhow::bail!("Independent client not connected")
        };
        for (id, value) in [("update-1", u64::MAX - 1), ("update-2", u64::MAX - 2)] {
            owner
                .send(Request {
                    id: id.into(),
                    command: Command::Update {
                        oid: oid.clone(),
                        value: SnmpAgentValue::Counter64(value),
                    },
                    cancel: CancellationToken::new(),
                })
                .map_err(anyhow::Error::msg)?;
            let Outcome::Running { points, .. } = next(&mut events, id)
                .await?
                .result
                .map_err(anyhow::Error::msg)?
            else {
                anyhow::bail!("Update lost service")
            };
            ensure!(points[0].value == SnmpAgentValue::Counter64(value));
            let request = SnmpCommand::Get {
                oids: vec![oid.clone()],
            }
            .request()
            .map_err(anyhow::Error::msg)?;
            let BackendResult::Operation(reply) = client
                .request(BackendCommand::Execute {
                    session_id: session_id.clone(),
                    request,
                })
                .await?
            else {
                anyhow::bail!("No readback")
            };
            ensure!(
                SnmpReply::decode(&reply.value)
                    .map_err(anyhow::Error::msg)?
                    .bindings[0]
                    .value
                    == DataValue::Unsigned(value)
            );
        }
        ensure!(definition.points[0].value == SnmpAgentValue::Counter64(u64::MAX));
        owner
            .send(Request {
                id: "stop".into(),
                command: Command::Stop,
                cancel: CancellationToken::new(),
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(matches!(
            next(&mut events, "stop")
                .await?
                .result
                .map_err(anyhow::Error::msg)?,
            Outcome::Stopped
        ));
        drop(UdpSocket::bind(address).await?);
        owner
            .send(Request {
                id: "restart".into(),
                command: Command::Start(config),
                cancel: CancellationToken::new(),
            })
            .map_err(anyhow::Error::msg)?;
        let Outcome::Running {
            info: fresh,
            points,
        } = next(&mut events, "restart")
            .await?
            .result
            .map_err(anyhow::Error::msg)?
        else {
            anyhow::bail!("No restart")
        };
        ensure!(points == definition.points);
        Ok::<_, anyhow::Error>(fresh.endpoint.authority())
    }
    .await;
    let cleanup = owner.shutdown().await;
    client.shutdown().await?;
    cleanup.map_err(anyhow::Error::msg)?;
    let address = result?;
    drop(UdpSocket::bind(address).await?);
    std::fs::write(output.join("saved-definition.json"), encoded)?;
    notifications::run(&output).await?;
    std::fs::write(output.join("result.txt"),"PASS: actual GUI service owner, application point editing and explicit wire-type reset, independent client readback, exact runtime updates, unchanged seeds, explicit stop and canceled-before-start, worker shutdown acknowledgement, Turso inactive credential-free restart. Notification sender and receiver owners verified independently. Native UI and external devices not claimed.\n")?;
    println!("{}", output.display());
    Ok(())
}
