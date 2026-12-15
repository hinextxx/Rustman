//! Finite real UDP notification lifecycles against independently configured upstream peers.
use async_snmp::{
    notification::{InformAckOutcome, NotificationAcceptance, NotificationReceiver},
    Auth, Client, DecodeConfig, Oid, Retry, UdpTransport, Value, VarBind, Version,
};
use rustman_iot_api::{
    snmp::{
        notification::{
            SnmpLocalAck, SnmpNotificationBinding, SnmpNotificationKind, SnmpNotificationSend,
            SnmpReceiverDefinition, SnmpReceiverStart, SnmpSendOutcome,
            MAX_NOTIFICATION_HISTORY_BYTES,
        },
        service::SnmpAgentValue,
        SnmpConnection,
    },
    DataValue,
};
use rustman_protocol_snmp::notification::{self, SnmpNotificationReceiver};
use std::{path::PathBuf, time::Duration};
use tokio::{
    net::UdpSocket,
    time::{sleep, timeout},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const COMMUNITY: &str = "rustman-notification-workflow";

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(35), Box::pin(workflow())).await?
}

async fn workflow() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?;
    assert!(root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?));
    let output = root.join(format!(
        "snmp-notification-workflows-{}",
        std::process::id()
    ));
    std::fs::create_dir(&output)?;
    let config = SnmpReceiverStart {
        definition: SnmpReceiverDefinition {
            bind: "127.0.0.1:0".parse()?,
            allowed_sources: vec!["127.0.0.1".parse()?],
        },
        community: COMMUNITY.into(),
        allow_network: false,
    };
    let definition = serde_json::to_string(&config.definition)?;
    assert!(!definition.contains(COMMUNITY) && !definition.contains("community"));
    assert!(!format!("{config:?}").contains(COMMUNITY));
    let receiver = SnmpNotificationReceiver::start(&config).await?;
    let address = receiver.address();
    assert_eq!(receiver.snapshot(0).await?.events.len(), 0);
    let mut collision = config.clone();
    collision.definition.bind = address;
    assert!(SnmpNotificationReceiver::start(&collision).await.is_err());
    collision.definition.bind = "0.0.0.0:0".parse()?;
    assert!(SnmpNotificationReceiver::start(&collision).await.is_err());

    verify_receive(&receiver, &output).await?;
    verify_send().await?;
    verify_source_policy(&config).await?;
    receiver.shutdown().await?;
    assert!(!receiver.snapshot(0).await?.running);
    drop(receiver);
    drop(UdpSocket::bind(address).await?);
    let receiver = SnmpNotificationReceiver::start(&config).await?;
    let dropped = receiver.address();
    drop(receiver);
    timeout(Duration::from_secs(1), async {
        loop {
            if let Ok(socket) = UdpSocket::bind(dropped).await {
                drop(socket);
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    std::fs::write(output.join("result.txt"),"PASS: independent upstream peers; v2c traps and inform acknowledgements; exact values and sources; wrong community/v1/malformed rejection; bounded row/byte retention; no automatic replay after cancel/timeout; explicit shutdown/Drop socket release. No v3, external device or native notification UI claim.\n")?;
    println!("{}", output.display());
    Ok(())
}

async fn verify_receive(
    receiver: &SnmpNotificationReceiver,
    output: &std::path::Path,
) -> Result<()> {
    let address = receiver.address();
    let transport = UdpTransport::builder()
        .bind("127.0.0.1:0")
        .max_message_size(8192)
        .build()
        .await?;
    let sender_address = transport.local_addr();
    let control = transport.control();
    let client = Client::builder(address, Auth::v2c(COMMUNITY))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(150))
        .decode_config(DecodeConfig::STRICT)
        .strict_source(true)
        .build_with(&transport)
        .await?;
    let oid: Oid = "1.3.6.1.4.1.99999.99".parse()?;
    let value_oid: Oid = "1.3.6.1.4.1.99999.1".parse()?;
    let bindings = vec![
        VarBind::new(value_oid.clone(), Value::Counter64(u64::MAX)),
        VarBind::new(
            "1.3.6.1.4.1.99999.2".parse()?,
            Value::OctetString(vec![0, 255, 128].into()),
        ),
    ];
    client.send_inform(&oid, 100, bindings.clone()).await?;
    wait_sequence(receiver, 1).await?;
    let event = receiver.snapshot(0).await?.events.remove(0);
    assert_eq!(event.kind, SnmpNotificationKind::Inform);
    assert_eq!(event.local_ack, SnmpLocalAck::Sent);
    assert_eq!(event.source, sender_address);
    assert_eq!(event.uptime_ticks, 100);
    assert_eq!(event.bindings[0].value, DataValue::Unsigned(u64::MAX));
    assert_eq!(event.bindings[1].value, DataValue::Bytes(vec![0, 255, 128]));
    client.send_trap(&oid, 101, bindings).await?;
    wait_sequence(receiver, 2).await?;
    assert_eq!(
        receiver.snapshot(1).await?.events[0].local_ack,
        SnmpLocalAck::NotApplicable
    );
    assert!(receiver.snapshot(3).await.is_err());

    verify_rejection(receiver, &transport, &client, &oid).await?;

    for tick in 0..140 {
        client.send_inform(&oid, tick, vec![]).await?;
    }
    wait_sequence(receiver, 143).await?;
    let rows = receiver.snapshot(0).await?;
    assert_eq!(rows.events.len(), 128);
    assert_eq!(rows.evicted, 15);
    let payload = vec![VarBind::new(
        value_oid,
        Value::OctetString(vec![255; 7000].into()),
    )];
    for tick in 0..20 {
        client.send_inform(&oid, tick, payload.clone()).await?;
    }
    wait_sequence(receiver, 163).await?;
    let snapshot = receiver.snapshot(0).await?;
    assert!(snapshot.events.len() < 128 && snapshot.evicted > 35);
    assert!(serde_json::to_vec(&snapshot.events)?.len() < MAX_NOTIFICATION_HISTORY_BYTES);
    std::fs::write(
        output.join("observations.json"),
        serde_json::to_vec_pretty(&snapshot)?,
    )?;

    drop(client);
    drop(transport);
    control.shutdown().await;
    drop(control);
    drop(UdpSocket::bind(sender_address).await?);
    Ok(())
}

async fn verify_rejection(
    receiver: &SnmpNotificationReceiver,
    transport: &UdpTransport,
    client: &Client<async_snmp::UdpHandle>,
    oid: &Oid,
) -> Result<()> {
    let address = receiver.address();
    let wrong = Client::builder(address, Auth::v2c("wrong-community"))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(100))
        .build_with(transport)
        .await?;
    assert!(wrong.send_inform(oid, 102, vec![]).await.is_err());
    drop(wrong);
    let v1 = Client::builder(address, Auth::v1(COMMUNITY))
        .build_with(transport)
        .await?;
    v1.send_trap(oid, 103, vec![]).await?;
    drop(v1);
    let malformed = UdpSocket::bind("127.0.0.1:0").await?;
    for packet in [&[0][..], &[0x30, 0x81, 0xff][..], &[0xff; 32][..]] {
        malformed.send_to(packet, address).await?;
    }
    client.send_inform(oid, 104, vec![]).await?;
    wait_sequence(receiver, 3).await?;
    assert_eq!(receiver.snapshot(2).await?.events[0].uptime_ticks, 104);
    assert!(receiver.snapshot(0).await?.policy_rejected >= 1);

    Ok(())
}

async fn verify_send() -> Result<()> {
    let oid: Oid = "1.3.6.1.4.1.99999.99".parse()?;
    // The owned sender talks to a separately configured upstream receiver.
    let peer = NotificationReceiver::builder()
        .bind("127.0.0.1:0")
        .community(COMMUNITY)
        .decode_config(DecodeConfig::STRICT)
        .max_message_size(8192)
        .acceptance_policy(|event| {
            if event.version == Version::V2c {
                NotificationAcceptance::Accept
            } else {
                NotificationAcceptance::Reject
            }
        })
        .build()
        .await?;
    let peer_address = peer.local_addr();
    let mut send = SnmpNotificationSend {
        target: SnmpConnection {
            host: "127.0.0.1".into(),
            port: peer_address.port(),
            community: COMMUNITY.into(),
            timeout_ms: 300,
        },
        kind: SnmpNotificationKind::Trap,
        trap_oid: oid.to_string(),
        uptime_ticks: 111,
        bindings: vec![SnmpNotificationBinding {
            oid: "1.3.6.1.4.1.99999.3".into(),
            value: SnmpAgentValue::Counter64(u64::MAX),
        }],
    };
    assert_eq!(
        notification::send(&send).await?,
        SnmpSendOutcome::DatagramSent
    );
    let trap = timeout(Duration::from_secs(1), peer.recv()).await??;
    assert!(trap.inform_ack.is_none());
    assert_eq!(
        trap.notification.varbinds()[0].value,
        Value::Counter64(u64::MAX)
    );
    send.kind = SnmpNotificationKind::Inform;
    let (outcome, observed) = tokio::join!(
        notification::send(&send),
        timeout(Duration::from_secs(1), peer.recv())
    );
    assert_eq!(outcome?, SnmpSendOutcome::ReceiverAcknowledged);
    assert!(matches!(
        observed??.inform_ack,
        Some(InformAckOutcome::Sent)
    ));
    send.bindings[0].oid = "1.3.6.1.2.1.1.3.0".into();
    assert!(notification::send(&send).await.is_err());
    assert!(timeout(Duration::from_millis(100), peer.recv())
        .await
        .is_err());
    send.bindings.clear();

    verify_cancel(send).await?;
    drop(peer);
    drop(UdpSocket::bind(peer_address).await?);
    Ok(())
}

async fn verify_cancel(mut send: SnmpNotificationSend) -> Result<()> {
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    send.target.port = silent.local_addr()?.port();
    send.target.timeout_ms = 150;
    let mut packet = [0; 8192];
    let (_, source) = {
        let pending = notification::send(&send);
        tokio::pin!(pending);
        tokio::select! { result=&mut pending => panic!("Unacknowledged inform completed: {result:?}"),
        packet=silent.recv_from(&mut packet) => packet? }
    };
    assert!(
        timeout(Duration::from_millis(250), silent.recv_from(&mut packet))
            .await
            .is_err()
    );
    timeout(Duration::from_secs(1), async {
        loop {
            if let Ok(socket) = UdpSocket::bind(source).await {
                drop(socket);
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    assert!(notification::send(&send).await.is_err());
    let _ = silent.recv_from(&mut packet).await?;
    assert!(
        timeout(Duration::from_millis(250), silent.recv_from(&mut packet))
            .await
            .is_err()
    );

    Ok(())
}
async fn wait_sequence(receiver: &SnmpNotificationReceiver, sequence: u64) -> Result<()> {
    timeout(Duration::from_secs(2), async {
        loop {
            if receiver.snapshot(0).await?.last_sequence >= sequence {
                return Ok::<(), String>(());
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await??;
    Ok(())
}

async fn verify_source_policy(config: &SnmpReceiverStart) -> Result<()> {
    let mut denied = config.clone();
    denied.definition.allowed_sources = vec!["127.0.0.2".parse()?];
    let receiver = SnmpNotificationReceiver::start(&denied).await?;
    let address = receiver.address();
    let command = SnmpNotificationSend {
        target: SnmpConnection {
            host: "127.0.0.1".into(),
            port: address.port(),
            community: COMMUNITY.into(),
            timeout_ms: 150,
        },
        kind: SnmpNotificationKind::Inform,
        trap_oid: "1.3.6.1.4.1.99999.99".into(),
        uptime_ticks: 0,
        bindings: Vec::new(),
    };
    assert!(notification::send(&command).await.is_err());
    let snapshot = receiver.snapshot(0).await?;
    assert_eq!(snapshot.events.len(), 0);
    assert_eq!(snapshot.policy_rejected, 1);
    receiver.shutdown().await?;
    drop(receiver);
    drop(UdpSocket::bind(address).await?);
    Ok(())
}
