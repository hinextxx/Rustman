//! Production SNMP owner, inactive definitions and real Turso restart; no unit cases.
use anyhow::{ensure, Context, Result};
use rustman_application::{
    documents::DocumentKey,
    records::{RecordMutation, RecordStore},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_iot_api::{
    snmp::{SnmpCommand, SnmpCompletion},
    DataValue,
};
use rustman_iot_application::snmp::{SnmpActivity, SnmpReadMode, SnmpWorkspaceDraft};
use std::{net::SocketAddr, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::UdpSocket,
    process::Command as Process,
    time::timeout,
};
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
    pub mod snmp;
}
use industrial::snmp::{self, Command, Request};
const COMMUNITY: &str = "rustman-daemon-fixture-secret";
const ROOT: &str = "1.3.6.1.4.1.99999";

async fn next(
    events: &mut tokio::sync::mpsc::Receiver<snmp::Event>,
    id: &str,
) -> Result<snmp::Event> {
    let event = timeout(Duration::from_secs(5), events.recv())
        .await?
        .context("SNMP owner ended")?;
    ensure!(event.id == id, "Response attribution mismatch");
    Ok(event)
}

async fn exercise(address: SocketAddr, output: &std::path::Path) -> Result<()> {
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug");
    let worker = target.join("rustman-storaged");
    let database = output.join("definitions.db");
    let draft = SnmpWorkspaceDraft {
        port: silent.local_addr()?.port(),
        timeout_ms: 500,
        mode: SnmpReadMode::Walk,
        oids: ROOT.into(),
        ..Default::default()
    };
    draft.validate().map_err(anyhow::Error::msg)?;
    ensure!(draft.connection(String::new()).is_err());
    let encoded = serde_json::to_string(&draft)?;
    for excluded in [
        COMMUNITY,
        "community",
        "polling",
        "connected",
        "pending",
        "session_id",
        "bindings",
    ] {
        ensure!(
            !encoded.contains(excluded),
            "Transient field retained in saved definitions"
        );
    }
    let key = DocumentKey::new("snmp-inactive-workspace", "acceptance")?;
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let committed = storage
        .commit(&[RecordMutation {
            key: key.clone(),
            expected_revision: None,
            value: Some(encoded.clone()),
        }])
        .await;
    storage.close().await;
    committed?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let loaded = storage.read(std::slice::from_ref(&key)).await;
    storage.close().await;
    let records = loaded?;
    let text = records[0]
        .as_ref()
        .and_then(|r| r.value.as_ref())
        .context("Missing definitions")?;
    ensure!(text == &encoded);
    let restored: SnmpWorkspaceDraft = serde_json::from_str(text)?;
    restored.validate().map_err(anyhow::Error::msg)?;
    ensure!(restored == draft);
    let mut invalid = restored.clone();
    invalid.oids = format!("{ROOT}, {ROOT}.1");
    ensure!(invalid.validate().is_err());
    invalid = restored.clone();
    invalid.pages = 65;
    ensure!(invalid.validate().is_err());
    let mut invalid_json = serde_json::to_value(&restored)?;
    invalid_json["community"] = COMMUNITY.into();
    ensure!(serde_json::from_value::<SnmpWorkspaceDraft>(invalid_json).is_err());
    let mut activity = SnmpActivity::default();
    ensure!(!activity.connected && !activity.polling && !activity.pending());
    ensure!(activity.begin("old".into()) && !activity.begin("overlap".into()));
    activity.stop();
    ensure!(activity.begin("current".into()));
    ensure!(!activity.finish("old", true) && activity.pending());
    ensure!(activity.finish("current", true));
    activity.stop();
    let (owner, mut events) = snmp::spawn();
    let result = async {
        let mut buffer = [0_u8; 4096];
        ensure!(
            timeout(Duration::from_millis(200), silent.recv_from(&mut buffer))
                .await
                .is_err(),
            "Reload/owner creation must not connect"
        );
        let cancel = CancellationToken::new();
        let mut live = restored.clone();
        live.port = address.port();
        owner
            .send(Request {
                id: "prepare".into(),
                command: Command::Connect(
                    live.connection(COMMUNITY.into())
                        .map_err(anyhow::Error::msg)?,
                ),
                cancel: cancel.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(next(&mut events, "prepare")
            .await?
            .result
            .map_err(anyhow::Error::msg)?
            .is_none());
        for id in ["read-1", "read-2"] {
            owner
                .send(Request {
                    id: id.into(),
                    command: Command::Read(live.command().map_err(anyhow::Error::msg)?),
                    cancel: cancel.clone(),
                })
                .map_err(anyhow::Error::msg)?;
            let reply = next(&mut events, id)
                .await?
                .result
                .map_err(anyhow::Error::msg)?
                .context("Missing observations")?;
            ensure!(reply.completion == SnmpCompletion::Complete && reply.bindings.len() == 32);
            ensure!(reply.bindings[0].value == DataValue::Unsigned(u64::MAX - 1));
            std::fs::write(
                output.join(format!("{id}.json")),
                serde_json::to_vec_pretty(&reply)?,
            )?;
        }
        cancel.cancel();
        let pending_cancel = CancellationToken::new();
        owner
            .send(Request {
                id: "silent".into(),
                command: Command::Connect(
                    restored
                        .connection(COMMUNITY.into())
                        .map_err(anyhow::Error::msg)?,
                ),
                cancel: pending_cancel.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(next(&mut events, "silent").await?.result.is_ok());
        owner
            .send(Request {
                id: "cancel".into(),
                command: Command::Read(SnmpCommand::Get {
                    oids: vec![format!("{ROOT}.1")],
                }),
                cancel: pending_cancel.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        let (_, source) = timeout(Duration::from_secs(2), silent.recv_from(&mut buffer)).await??;
        pending_cancel.cancel();
        ensure!(next(&mut events, "cancel").await?.result.is_err());
        drop(UdpSocket::bind(source).await?);
        ensure!(
            timeout(Duration::from_millis(600), silent.recv_from(&mut buffer))
                .await
                .is_err()
        );
        let fresh = CancellationToken::new();
        owner
            .send(Request {
                id: "reconnect".into(),
                command: Command::Connect(
                    live.connection(COMMUNITY.into())
                        .map_err(anyhow::Error::msg)?,
                ),
                cancel: fresh.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(next(&mut events, "reconnect").await?.result.is_ok());
        owner
            .send(Request {
                id: "after-cancel".into(),
                command: Command::Read(live.command().map_err(anyhow::Error::msg)?),
                cancel: fresh,
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(
            next(&mut events, "after-cancel")
                .await?
                .result
                .map_err(anyhow::Error::msg)?
                .context("Missing readback")?
                .bindings
                .len()
                == 32
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    owner.shutdown().await.map_err(anyhow::Error::msg)?;
    result?;
    ensure!(owner
        .send(Request {
            id: "late".into(),
            command: Command::Read(restored.command().map_err(anyhow::Error::msg)?),
            cancel: CancellationToken::new()
        })
        .is_err());
    println!("PASS: production GUI worker, explicit read/reconnect, pending cancel/no replay, inactive credential-free definitions, real Turso restart, bounded single-flight state");
    Ok(())
}

async fn qualify() -> Result<()> {
    let output = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .canonicalize()?
        .join(format!("snmp-workspace-{}", std::process::id()));
    ensure!(output.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?));
    std::fs::create_dir(&output)?;
    let path =
        PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/examples/snmp_boundary");
    let mut fixture = Process::new(path)
        .arg("--agent-fixture")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let result = async {
        let mut reader = BufReader::new(fixture.stdout.take().context("Fixture stdout")?);
        let mut address = String::new();
        timeout(Duration::from_secs(5), reader.read_line(&mut address)).await??;
        let address: SocketAddr = address.trim().parse()?;
        exercise(address, &output).await?;
        Ok::<_, anyhow::Error>(address)
    }
    .await;
    drop(fixture.stdin.take());
    let exited = timeout(Duration::from_secs(5), fixture.wait()).await??;
    let address = result?;
    ensure!(exited.success());
    drop(UdpSocket::bind(address).await?);
    std::fs::write(output.join("result.txt"), "PASS: production GUI SNMP worker and application definitions; Turso restart without credentials or active work; explicit reads, cancellation/reconnect and port release. Native UI and external devices not claimed.\n")?;
    println!("Evidence: {}", output.display());
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(60), qualify()).await?
}
