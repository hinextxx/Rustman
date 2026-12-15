use rustman_iot_api::{
    bacnet::{BacnetCommand, BacnetReply},
    ConnectionOptions, DataValue, Endpoint, OperationKind, OperationRequest,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_protocol_bacnet::{BacnetIpConnector, BacnetIpSimulator, BacnetIpSimulatorConfig};
use std::{collections::BTreeMap, time::Duration};

async fn session(sim: &BacnetIpSimulator) -> Box<dyn ProtocolSession> {
    let mut options = ConnectionOptions::new(
        Endpoint::new("127.0.0.1", sim.address().port()),
        Duration::from_millis(500),
    );
    options
        .endpoint
        .options
        .insert("local_interface".into(), "127.0.0.1".into());
    BacnetIpConnector.connect(options).await.expect("connect")
}
async fn execute(client: &mut dyn ProtocolSession, command: BacnetCommand) -> BacnetReply {
    let reply = client
        .execute(command.request().expect("valid request"))
        .await
        .expect("operation");
    BacnetReply::decode(&reply.value).expect("typed reply")
}
async fn write(client: &mut dyn ProtocolSession, value: DataValue, priority: u64) {
    client
        .execute(OperationRequest {
            operation: OperationKind::Write,
            target: "analog-value:1/present-value".into(),
            quantity: None,
            value: Some(value),
            options: BTreeMap::from([("priority".into(), DataValue::Unsigned(priority))]),
        })
        .await
        .expect("write");
}
async fn read(client: &mut dyn ProtocolSession, target: &str) -> DataValue {
    client
        .execute(OperationRequest {
            operation: OperationKind::Read,
            target: target.into(),
            quantity: None,
            value: None,
            options: BTreeMap::new(),
        })
        .await
        .expect("read")
        .value
}

#[tokio::test]
async fn bacnet_discovers_browses_mixed_properties_and_command_priorities() {
    let sim = BacnetIpSimulator::start(BacnetIpSimulatorConfig::default())
        .await
        .expect("simulator");
    let mut client = session(&sim).await;
    let found = execute(
        &mut *client,
        BacnetCommand::Discover {
            low: 389_001,
            high: 389_001,
            window_ms: 200,
            lan_scope: false,
        },
    )
    .await;
    assert_eq!(found.devices.len(), 1);
    assert_eq!(found.devices[0].port, sim.address().port());
    let page = execute(
        &mut *client,
        BacnetCommand::Browse {
            device: 389_001,
            start: 1,
        },
    )
    .await;
    assert_eq!(page.properties.len(), 6);
    assert!(page.properties.iter().all(|p| p.error.is_none()));
    for sequential in [false, true] {
        let reply = execute(
            &mut *client,
            BacnetCommand::ReadProperties {
                targets: vec![
                    "analog-value:1/present-value".into(),
                    "analog-value:1/9999".into(),
                    "analog-value:2/object-name".into(),
                ],
                sequential,
            },
        )
        .await;
        assert_eq!(reply.properties[0].value, Some(DataValue::Float(21.5)));
        assert!(reply.properties[1].error.is_some());
        assert!(reply.properties[2].value.is_some());
    }
    write(&mut *client, DataValue::Float(70.0), 8).await;
    write(&mut *client, DataValue::Float(90.0), 4).await;
    assert_eq!(
        read(&mut *client, "analog-value:1/present-value").await,
        DataValue::Float(90.0)
    );
    assert_eq!(
        read(&mut *client, "analog-value:1/priority-array[4]").await,
        DataValue::Float(90.0)
    );
    write(&mut *client, DataValue::Null, 4).await;
    assert_eq!(
        read(&mut *client, "analog-value:1/present-value").await,
        DataValue::Float(70.0)
    );
    assert_eq!(
        read(&mut *client, "analog-value:1/priority-array[4]").await,
        DataValue::Null
    );
    client.disconnect().await.expect("disconnect");
    sim.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn bacnet_cov_delivers_changes_renews_expires_and_cleans_up() {
    let sim = BacnetIpSimulator::start(BacnetIpSimulatorConfig::default())
        .await
        .expect("simulator");
    let mut client = session(&sim).await;
    let mut writer = session(&sim).await;
    let target = "analog-value:1/present-value".to_string();
    execute(
        &mut *client,
        BacnetCommand::Subscribe {
            target: target.clone(),
            lifetime: 2,
            renew: true,
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(2400)).await;
    write(&mut *writer, DataValue::Float(42.0), 8).await;
    let mut observed = false;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let reply = execute(&mut *client, BacnetCommand::Notifications).await;
        if reply
            .properties
            .iter()
            .any(|p| p.value == Some(DataValue::Float(42.0)))
        {
            observed = true;
            break;
        }
    }
    assert!(
        observed,
        "COV must deliver a changed value beyond the initial lease"
    );
    let stopped = execute(
        &mut *client,
        BacnetCommand::Unsubscribe {
            target: target.clone(),
        },
    )
    .await;
    assert_eq!(stopped.leases.len(), 0);
    assert_eq!(stopped.properties.len(), 0);
    execute(
        &mut *client,
        BacnetCommand::Subscribe {
            target: target.clone(),
            lifetime: 2,
            renew: false,
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(2300)).await;
    let expired = execute(&mut *client, BacnetCommand::Notifications).await;
    assert!(expired.leases[0].state.contains("Expired"));
    execute(
        &mut *client,
        BacnetCommand::Unsubscribe {
            target: target.clone(),
        },
    )
    .await;
    execute(
        &mut *client,
        BacnetCommand::Subscribe {
            target,
            lifetime: 2,
            renew: true,
        },
    )
    .await;
    client.disconnect().await.expect("active lease cleanup");
    writer.disconnect().await.expect("writer cleanup");
    sim.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn bacnet_failed_batch_does_not_silently_fall_back() {
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut client = BacnetIpConnector.connect(ConnectionOptions::new(
        Endpoint::new("127.0.0.1", silent.local_addr().unwrap().port()), Duration::from_millis(80),
    )).await.unwrap();
    let reply = execute(&mut *client, BacnetCommand::ReadProperties {
        targets: vec!["analog-value:1/present-value".into(), "analog-value:2/present-value".into()], sequential: false,
    }).await;
    assert_eq!(reply.properties.len(), 2);
    assert!(reply.properties.iter().all(|p|p.error.is_some()));
    assert!(reply.message.contains("No automatic fallback"));
    let mut packet = [0;4096];
    silent.recv_from(&mut packet).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(50), silent.recv_from(&mut packet)).await.is_err());
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn bacnet_renewal_failure_is_visible_without_polling_fallback() {
    let sim = BacnetIpSimulator::start(BacnetIpSimulatorConfig::default()).await.unwrap();
    let mut client = session(&sim).await;
    execute(&mut *client, BacnetCommand::Subscribe {
        target: "analog-value:1/present-value".into(), lifetime: 2, renew: true,
    }).await;
    sim.shutdown().await.unwrap();
    let mut interrupted = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let reply = execute(&mut *client, BacnetCommand::Notifications).await;
        if reply.leases[0].state.starts_with("Interrupted") { interrupted = true; break; }
    }
    assert!(interrupted);
    // Remote cancellation cannot succeed; local tasks and socket still close.
    let _ = client.disconnect().await;
}
