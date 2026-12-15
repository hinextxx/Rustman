//! Server-acknowledged settings, not a lossless queue or delivery-rate guarantee.
use rustman_iot_api::{ConnectionOptions, DataValue, Endpoint, OpcUaMonitorGroup, OperationKind};
use rustman_iot_runtime::ProtocolConnector;
use rustman_protocol_opcua::{OpcUaConnector, OpcUaSimulator, OpcUaSimulatorConfig};
use std::{path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Isolated volume root required".into());
    }
    let directory = root.join(format!("opcua-monitor-parameters-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let server = OpcUaSimulator::start(OpcUaSimulatorConfig::default()).await?;
    let address = server.address();
    let mut client = OpcUaConnector
        .connect(ConnectionOptions::new(
            Endpoint::new(address.ip().to_string(), address.port()),
            Duration::from_secs(5),
        ))
        .await?;
    let mut ids = Vec::new();
    let mut evidence = String::from(
        "Internal loopback acknowledgement evidence only; no delivery-rate or queue-overflow semantics claim.\n",
    );
    for (name, publishing, sampling, queue, discard, deadband) in [
        ("Fast", 100, 100, 1, false, ""),
        ("Slow", 1000, 500, 4, true, "10"),
    ] {
        let config = OpcUaMonitorGroup {
            name: name.into(),
            nodes: vec![format!("ns={};s=counter", server.namespace_index())],
            publishing_ms: publishing,
            sampling_ms: sampling,
            queue_size: queue,
            discard_oldest: discard,
            absolute_deadband: deadband.into(),
        };
        let response = client
            .execute(config.request(OperationKind::Subscribe))
            .await?
            .value;
        let DataValue::Object(group) = &response else {
            return Err("Missing group acknowledgement".into());
        };
        assert!(
            matches!(group.get("revised_publishing_ms"), Some(DataValue::Unsigned(value)) if *value > 0)
        );
        let DataValue::List(rows) = &group["items"] else {
            return Err("Missing item results".into());
        };
        let DataValue::Object(row) = &rows[0] else {
            return Err("Missing item acknowledgement".into());
        };
        assert_eq!(row["creation_status"], DataValue::Text("Good".into()));
        assert!(
            matches!(row.get("revised_sampling_ms"), Some(DataValue::Float(value)) if value.is_finite() && *value >= 0.0)
        );
        assert!(
            matches!(row.get("revised_queue_size"), Some(DataValue::Unsigned(value)) if *value >= 1)
        );
        ids.push(group["subscription_id"].clone());
        evidence.push_str(&format!(
            "Requested: {config:?}\nAcknowledged: {response:?}\n"
        ));
        let mut changed = config.clone();
        changed.queue_size += 1;
        assert!(
            client
                .execute(changed.request(OperationKind::Subscribe))
                .await
                .is_err(),
            "Settings changes require explicit Stop, not silent item recreation"
        );
    }
    assert_ne!(ids[0], ids[1]);
    client.disconnect().await?;
    server.shutdown().await?;
    drop(tokio::net::TcpListener::bind(address).await?);
    evidence.push_str("PASS: two independent group acknowledgements expose server publishing/sample/queue settings; active setting mutation rejected; disconnect/shutdown/rebind complete.\n");
    std::fs::write(directory.join("result.txt"), evidence)?;
    println!("PASS: OPC UA monitor parameters {}", directory.display());
    Ok(())
}
