//! Finite independent client/owned agent workflows, not device qualification.
use async_snmp::{Auth, Client, DecodeConfig, Retry, UdpTransport, Value};
use rustman_iot_api::{
    snmp::{
        service::{SnmpAgentDefinition, SnmpAgentPoint, SnmpAgentStart, SnmpAgentValue as Seed},
        SnmpCommand, SnmpCompletion, SnmpConnection,
    },
    DataValue,
};
use rustman_protocol_snmp::{service::SnmpAgentService, SnmpSession};
use std::{path::PathBuf, time::Duration};
use tokio::{net::UdpSocket, time::timeout};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ROOT: &str = "1.3.6.1.4.1.99999";
const COMMUNITY: &str = "rustman-owned-agent-fixture";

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
    let output = root.join(format!("snmp-owned-agent-{}", std::process::id()));
    std::fs::create_dir(&output)?;
    let definition = SnmpAgentDefinition {
        bind: "127.0.0.1:0".parse()?,
        subtree: ROOT.into(),
        points: [
            Seed::Counter64(u64::MAX),
            Seed::OctetString(vec![0, 255, 128]),
            Seed::Integer(i32::MIN),
            Seed::ObjectIdentifier(format!("{ROOT}.8.0")),
            Seed::IpAddress("127.0.0.1".parse()?),
            Seed::Counter32(u32::MAX),
            Seed::Gauge32(u32::MAX),
            Seed::TimeTicks(12345),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, value)| SnmpAgentPoint {
            oid: format!("{ROOT}.{}.0", index + 1),
            name: format!("Point {}", index + 1),
            value,
        })
        .collect(),
    };
    let start = SnmpAgentStart {
        definition: definition.clone(),
        community: COMMUNITY.into(),
        allow_network: false,
    };
    assert!(!format!("{start:?}").contains(COMMUNITY));
    let saved = serde_json::to_string(&definition)?;
    assert!(!saved.contains(COMMUNITY) && !saved.contains("allow_network"));
    assert_eq!(
        serde_json::from_str::<SnmpAgentDefinition>(&saved)?,
        definition
    );

    let probe = UdpSocket::bind("127.0.0.1:0").await?;
    let free = probe.local_addr()?;
    drop(probe);
    for invalid in ["1.3.6.1.4.1.99998.1", "1.3.6.1.4.1.099999.1", "9.1", ""] {
        let mut config = start.clone();
        config.definition.bind = free;
        config.definition.points[0].oid = invalid.into();
        assert!(SnmpAgentService::start(&config).await.is_err());
        drop(UdpSocket::bind(free).await?);
    }
    let mut invalid = start.clone();
    invalid.definition.bind = "0.0.0.0:0".parse()?;
    assert!(SnmpAgentService::start(&invalid).await.is_err());
    invalid.definition.bind = definition.bind;
    invalid.community.clear();
    assert!(SnmpAgentService::start(&invalid).await.is_err());
    invalid = start.clone();
    invalid
        .definition
        .points
        .push(invalid.definition.points[0].clone());
    assert!(SnmpAgentService::start(&invalid).await.is_err());

    let service = SnmpAgentService::start(&start).await?;
    let address = service.address();
    let mut collision = start.clone();
    collision.definition.bind = address;
    let Err(error) = SnmpAgentService::start(&collision).await else {
        return Err("Duplicate listener unexpectedly admitted".into());
    };
    assert!(!error.contains(COMMUNITY));
    let transport = UdpTransport::builder().bind("127.0.0.1:0").build().await?;
    let control = transport.control();
    let client_address = transport.local_addr();
    let client = Client::builder(address, Auth::v2c(COMMUNITY))
        .request_timeout(Duration::from_millis(250))
        .retry(Retry::none())
        .strict_source(true)
        .decode_config(DecodeConfig::STRICT)
        .build_with(&transport)
        .await?;
    let first = definition.points[0].oid.parse()?;
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX)
    );
    assert!(client.set(&first, Value::Counter64(0)).await.is_err());
    assert_eq!(
        client
            .get(&format!("{ROOT}.9.0").parse()?)
            .await?
            .single()
            .unwrap()
            .value,
        Value::NoSuchObject
    );
    assert_eq!(
        client
            .get_next(&definition.points[7].oid.parse()?)
            .await?
            .single()
            .unwrap()
            .value,
        Value::EndOfMibView
    );
    for auth in [Auth::v1(COMMUNITY), Auth::v2c("wrong-community")] {
        let denied = Client::builder(address, auth)
            .retry(Retry::none())
            .request_timeout(Duration::from_millis(100))
            .build_with(&transport)
            .await?;
        assert!(denied.get(&first).await.is_err());
    }
    let malformed = UdpSocket::bind("127.0.0.1:0").await?;
    for packet in [&[0][..], &[0x30, 0x81, 0xff][..], &[0xff; 32][..]] {
        malformed.send_to(packet, address).await?;
    }
    drop(malformed);
    service
        .update(&definition.points[0].oid, Seed::Counter64(u64::MAX - 1))
        .await?;
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX - 1)
    );
    assert!(service
        .update(&definition.points[0].oid, Seed::Integer(1))
        .await
        .is_err());
    assert!(service
        .update(&definition.points[1].oid, Seed::OctetString(vec![0; 1025]))
        .await
        .is_err());
    assert!(service
        .update(&format!("{ROOT}.99.0"), Seed::Counter64(1))
        .await
        .is_err());
    assert_eq!(service.points()?[0].value, Seed::Counter64(u64::MAX - 1));
    assert_eq!(definition.points[0].value, Seed::Counter64(u64::MAX));

    let mut session = SnmpSession::connect(&SnmpConnection {
        host: address.ip().to_string(),
        port: address.port(),
        community: COMMUNITY.into(),
        timeout_ms: 500,
    })
    .await?;
    let reply = session
        .execute(&SnmpCommand::Walk {
            root: ROOT.into(),
            rows: 16,
            pages: 8,
        })
        .await?;
    assert_eq!(reply.completion, SnmpCompletion::Complete);
    assert_eq!(reply.bindings.len(), 8);
    assert_eq!(reply.bindings[0].value, DataValue::Unsigned(u64::MAX - 1));
    assert_eq!(reply.bindings[1].value, DataValue::Bytes(vec![0, 255, 128]));
    assert_eq!(
        reply.bindings[2].value,
        DataValue::Signed(i64::from(i32::MIN))
    );
    assert_eq!(
        reply.bindings[3].value,
        DataValue::Text(format!("{ROOT}.8.0"))
    );
    assert_eq!(reply.bindings[4].value, DataValue::Text("127.0.0.1".into()));
    assert_eq!(
        reply.bindings[5].value,
        DataValue::Unsigned(u64::from(u32::MAX))
    );
    assert_eq!(
        reply.bindings[6].value,
        DataValue::Unsigned(u64::from(u32::MAX))
    );
    assert_eq!(reply.bindings[7].value, DataValue::Unsigned(12345));
    std::fs::write(
        output.join("observed.json"),
        serde_json::to_vec_pretty(&reply)?,
    )?;
    std::fs::write(output.join("saved-definition.json"), saved)?;
    session.disconnect().await;
    service.shutdown().await?;
    service.shutdown().await?;
    assert!(service
        .update(&definition.points[0].oid, Seed::Counter64(1))
        .await
        .is_err());
    assert!(client.get(&first).await.is_err());
    drop(UdpSocket::bind(address).await?);
    drop(client);
    drop(transport);
    control.shutdown().await;
    drop(control);
    drop(UdpSocket::bind(client_address).await?);

    let restarted = SnmpAgentService::start(&start).await?;
    assert_eq!(restarted.points()?, definition.points);
    let restarted_address = restarted.address();
    drop(restarted);
    timeout(Duration::from_secs(1), async {
        loop {
            match UdpSocket::bind(restarted_address).await {
                Ok(socket) => {
                    drop(socket);
                    return Ok::<(), std::io::Error>(());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                    tokio::task::yield_now().await;
                }
                Err(error) => return Err(error),
            }
        }
    })
    .await??;
    std::fs::write(output.join("result.txt"),"PASS: independent upstream client and owned v2c agent, typed exact values, bounded walk, read-only VACM, denied v1/wrong community/SET, malformed recovery, validated local update, unchanged saved seeds, credential-free definition, invalid admission before bind, bind collision, shutdown/rebind and drop cleanup. Internal loopback only; no v3, notification product or device qualification.\n")?;
    println!("{}", output.display());
    Ok(())
}
