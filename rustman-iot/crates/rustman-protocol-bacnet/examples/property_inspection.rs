//! Finite internal `BACnet` array, command priority and lease inspection workflow.
use rustman_iot_api::{
    ConnectionOptions, DataValue, Endpoint, OperationKind, OperationRequest,
    bacnet::{BacnetCommand, BacnetReply},
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_protocol_bacnet::{BacnetIpConnector, BacnetIpSimulator, BacnetIpSimulatorConfig};
use std::fmt::Write as _;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(20), qualify()).await?
}

async fn command(client: &mut dyn ProtocolSession, command: BacnetCommand) -> Result<BacnetReply> {
    let response = client.execute(command.request()?).await?;
    Ok(BacnetReply::decode(&response.value)?)
}

async fn read(
    client: &mut dyn ProtocolSession,
    targets: &[&str],
    sequential: bool,
) -> Result<BacnetReply> {
    command(
        client,
        BacnetCommand::ReadProperties {
            targets: targets.iter().map(|value| (*value).into()).collect(),
            sequential,
        },
    )
    .await
}

async fn write(client: &mut dyn ProtocolSession, value: DataValue, priority: u64) -> Result<()> {
    client
        .execute(OperationRequest {
            operation: OperationKind::Write,
            target: "analog-value:1/present-value".into(),
            quantity: None,
            value: Some(value),
            options: BTreeMap::from([("priority".into(), DataValue::Unsigned(priority))]),
        })
        .await?;
    Ok(())
}

#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped acceptance root required".into());
    }
    let directory = root.join(format!("bacnet-property-inspection-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let server = BacnetIpSimulator::start(BacnetIpSimulatorConfig::default()).await?;
    let address = server.address();
    let options = ConnectionOptions::new(
        Endpoint::new("127.0.0.1", address.port()),
        Duration::from_secs(1),
    );
    let mut client = BacnetIpConnector.connect(options.clone()).await?;
    let targets = [
        "device:389001/object-list[0]",
        "device:389001/object-list[1]",
        "device:389001/object-list[7]",
        "analog-value:1/priority-array[0]",
        "analog-value:1/priority-array[4]",
        "analog-value:1/priority-array[16]",
        "analog-value:1/priority-array[17]",
        "analog-value:1/status-flags",
        "integer-value:1/present-value",
        "character-string-value:1/present-value",
        "analog-value:1/9999",
    ];
    let mut evidence = String::from(
        "Internal loopback only; not routed BACnet, NIC isolation, physical actuation or generated COV qualification.\n",
    );
    for sequential in [false, true] {
        let reply = read(&mut *client, &targets, sequential).await?;
        assert_eq!(reply.properties.len(), targets.len());
        let values = &reply.properties;
        assert_eq!(values[0].value, Some(DataValue::Unsigned(6)));
        assert!(matches!(values[1].value, Some(DataValue::Object(_))));
        assert_eq!(values[3].value, Some(DataValue::Unsigned(16)));
        for index in [4, 5] {
            assert_eq!(values[index].value, Some(DataValue::Null));
            assert!(values[index].error.is_none());
        }
        assert!(matches!(values[7].value, Some(DataValue::Object(_))));
        assert_eq!(values[8].value, Some(DataValue::Signed(0)));
        assert!(matches!(values[9].value, Some(DataValue::Text(_))));
        for index in [2, 6, 10] {
            assert!(values[index].value.is_none());
            assert!(values[index].error.is_some());
        }
        writeln!(evidence, "Sequential={sequential}: {reply:?}")?;
    }
    let inspection = [
        "analog-value:1/present-value",
        "analog-value:1/priority-array[4]",
        "analog-value:1/priority-array[8]",
        "analog-value:1/relinquish-default",
    ];
    let baseline = read(&mut *client, &inspection, false).await?;
    let fallback = baseline.properties[3].value.clone();
    write(&mut *client, DataValue::Float(70.0), 8).await?;
    write(&mut *client, DataValue::Float(90.0), 4).await?;
    let overridden = read(&mut *client, &inspection, false).await?;
    assert_eq!(overridden.properties[0].value, Some(DataValue::Float(90.0)));
    assert_eq!(overridden.properties[2].value, Some(DataValue::Float(70.0)));
    write(&mut *client, DataValue::Null, 4).await?;
    let released = read(&mut *client, &inspection, false).await?;
    assert_eq!(released.properties[0].value, Some(DataValue::Float(70.0)));
    assert_eq!(released.properties[1].value, Some(DataValue::Null));
    write(&mut *client, DataValue::Null, 8).await?;
    let released = read(&mut *client, &inspection, false).await?;
    assert_eq!(released.properties[0].value, fallback);
    assert_eq!(released.properties[2].value, Some(DataValue::Null));
    writeln!(evidence, "Explicit priority 4/8 writes and relinquish, readback: {released:?}")?;

    let reply = command(
        &mut *client,
        BacnetCommand::Subscribe {
            target: inspection[0].into(),
            lifetime: 2,
            renew: false,
        },
    )
    .await?;
    assert_eq!(reply.leases.len(), 1);
    let lease = &reply.leases[0];
    assert!(lease.process_id > 0);
    assert!(!lease.automatic_renewal);
    assert_eq!(lease.requested_lifetime_s, 2);
    assert!(lease.remaining_ms.is_some_and(|ms| ms > 0 && ms <= 2000));
    tokio::time::sleep(Duration::from_millis(2300)).await;
    let expired = command(&mut *client, BacnetCommand::Notifications).await?;
    assert!(expired.leases[0].state.starts_with("Expired"));
    assert_eq!(expired.leases[0].remaining_ms, Some(0));
    writeln!(evidence, "Non-renewing local expiry: {expired:?}")?;
    let cleared = command(
        &mut *client,
        BacnetCommand::Unsubscribe {
            target: inspection[0].into(),
        },
    )
    .await?;
    assert!(cleared.leases.is_empty() && cleared.properties.is_empty());
    let renewed = command(
        &mut *client,
        BacnetCommand::Subscribe {
            target: inspection[0].into(),
            lifetime: 2,
            renew: true,
        },
    )
    .await?;
    assert!(renewed.leases[0].automatic_renewal);
    assert_eq!(
        renewed.leases[0].remaining_ms, None,
        "No invented managed expiry clock"
    );
    client.disconnect().await?;
    let mut reopened = BacnetIpConnector.connect(options).await?;
    let inactive = command(&mut *reopened, BacnetCommand::Notifications).await?;
    assert!(inactive.leases.is_empty() && inactive.properties.is_empty());
    reopened.disconnect().await?;
    server.shutdown().await?;
    drop(tokio::net::UdpSocket::bind(address).await?);
    evidence.push_str("PASS: array lengths/elements/bounds; mixed RPM/sequential outcomes; Null distinct from error; explicit priority/relinquish readback; requested lease/local expiry; no invented managed deadline; reconnect inactive; shutdown/rebind.\n");
    std::fs::write(directory.join("result.txt"), evidence)?;
    println!("PASS: {}", directory.display());
    Ok(())
}
