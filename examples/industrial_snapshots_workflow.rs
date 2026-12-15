//! Internal process-loopback evidence, not external-device qualification.
use anyhow::{ensure, Result};
use rustman_iot_api::*;
use rustman_iot_application::acquisition::{comparison::ValueComparison, *};
use rustman_iot_client::ChildBackendClient;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("industrial-snapshots-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-iotd");
    let mut client = ChildBackendClient::spawn(worker)?;
    let result = exercise(&mut client, &root).await;
    client.shutdown().await?;
    result?;
    std::fs::write(
        root.join("receipt.json"),
        r#"{"result":"passed","scope":"internal Modbus and OPC UA loopback; exact comparison and identity/bounds guards"}"#,
    )?;
    println!("PASS {}", root.display());
    Ok(())
}
fn capture(protocol: &ProtocolId, target: &str, value: &DataValue) -> Result<ValueCapture> {
    let mut budget = MAX_CAPTURE_BYTES;
    let value = CapturedValue::capture(value, &mut budget).map_err(anyhow::Error::msg)?;
    ValueCapture::new(
        protocol.to_string(),
        "Fixture".into(),
        "list-1".into(),
        "1".into(),
        vec![AcquiredRow {
            id: "point-1".into(),
            name: "Fixture".into(),
            target: target.into(),
            unit: None,
            data_type: "exact".into(),
            enabled: true,
            status: "Fresh".into(),
            value: Some(value),
            raw: None,
            received_unix_ms: Some("1".into()),
            source_timestamp: None,
            server_timestamp: None,
            selected: false,
            visible: true,
        }],
    )
    .map_err(anyhow::Error::msg)
}
async fn execute(
    client: &mut ChildBackendClient,
    session_id: &SessionId,
    target: &str,
    value: Option<DataValue>,
    kind: &str,
) -> Result<DataValue> {
    let request = OperationRequest {
        operation: if value.is_some() {
            OperationKind::Write
        } else {
            OperationKind::Read
        },
        target: target.into(),
        quantity: Some(1),
        value,
        options: BTreeMap::from([("data_type".into(), DataValue::Text(kind.into()))]),
    };
    let BackendResult::Operation(reply) = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request,
        })
        .await?
    else {
        anyhow::bail!("Missing operation reply")
    };
    Ok(reply.value)
}
async fn exercise(client: &mut ChildBackendClient, root: &std::path::Path) -> Result<()> {
    for (protocol, target, kind, next) in [
        (ProtocolId::ModbusTcp, "holding:0", "uint16", 65535),
        (ProtocolId::OpcUa, "ns=2;s=value", "uint64", u64::MAX),
    ] {
        let mut profile = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
        if protocol == ProtocolId::OpcUa {
            profile.points.push(SimulatorDataPoint::new(
                "value",
                "",
                "Value",
                "value",
                kind,
                DataValue::Unsigned(1),
                SimulatorPointAccess::ReadWrite,
            ));
        }
        let BackendResult::SimulatorStarted(service) = client
            .request(BackendCommand::StartConfiguredSimulator { profile })
            .await?
        else {
            anyhow::bail!("Missing service")
        };
        let BackendResult::Connected { session_id } = client
            .request(BackendCommand::Connect {
                protocol: protocol.clone(),
                options: ConnectionOptions::new(service.endpoint.clone(), Duration::from_secs(3)),
            })
            .await?
        else {
            anyhow::bail!("Missing session")
        };
        let before = execute(client, &session_id, target, None, kind).await?;
        let baseline = Arc::new(capture(&protocol, target, &before)?);
        execute(
            client,
            &session_id,
            target,
            Some(DataValue::Unsigned(next)),
            kind,
        )
        .await?;
        let after = execute(client, &session_id, target, None, kind).await?;
        let current = capture(&protocol, target, &after)?;
        let comparison = ValueComparison::between(baseline.clone(), Arc::new(current.clone()))
            .map_err(anyhow::Error::msg)?;
        ensure!(comparison.rows[0].value_changed && !comparison.rows[0].definition_changed);
        let json = comparison.json().map_err(anyhow::Error::msg)?;
        ensure!(String::from_utf8_lossy(&json).contains(&next.to_string()));
        std::fs::write(root.join(format!("{kind}.json")), json)?;
        let mut missing = current.clone();
        missing.rows[0].value = None;
        missing.rows[0].status = "Stale".into();
        let delta = ValueComparison::between(baseline.clone(), Arc::new(missing))
            .map_err(anyhow::Error::msg)?;
        ensure!(delta.rows[0].value_changed && delta.rows[0].status_changed);
        let mut replaced = current.clone();
        replaced.rows[0].id = "new-point".into();
        ensure!(
            ValueComparison::between(baseline.clone(), Arc::new(replaced))
                .map_err(anyhow::Error::msg)?
                .rows
                .len()
                == 2
        );
        let mut wrong = current.clone();
        wrong.source_id = "other-list".into();
        ensure!(ValueComparison::between(baseline.clone(), Arc::new(wrong)).is_err());
        let mut wrong = current.clone();
        wrong.rows.push(wrong.rows[0].clone());
        ensure!(ValueComparison::between(baseline.clone(), Arc::new(wrong)).is_err());
        let mut wrong = current.clone();
        wrong.rows[0].value = Some(CapturedValue::Text("x".repeat(MAX_CAPTURE_BYTES)));
        ensure!(ValueComparison::between(baseline.clone(), Arc::new(wrong)).is_err());
        let mut timed = current.clone();
        timed.rows[0].received_unix_ms = Some("2".into());
        let delta = ValueComparison::between(Arc::new(current), Arc::new(timed))
            .map_err(anyhow::Error::msg)?;
        ensure!(!delta.rows[0].value_changed && delta.rows[0].timestamps_changed);
        client
            .request(BackendCommand::Disconnect { session_id })
            .await?;
        client
            .request(BackendCommand::StopSimulator {
                simulator_id: service.id,
            })
            .await?;
        drop(tokio::net::TcpListener::bind(service.endpoint.authority()).await?);
    }
    Ok(())
}
