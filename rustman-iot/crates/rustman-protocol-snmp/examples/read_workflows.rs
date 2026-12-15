//! Finite adapter/agent and adversarial upstream-encoded peer workflows.
use async_snmp::{
    handler::{
        BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
    },
    message::{CommunityMessage, Message},
    pdu::ResponsePdu,
    Agent, DecodeConfig, Oid, Value, VarBind, Version,
};
use rustman_iot_api::{
    snmp::{SnmpCommand, SnmpCompletion, SnmpConnection, SnmpValueKind, MAX_REPLY_BYTES},
    DataValue,
};
use rustman_protocol_snmp::SnmpSession;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ROOT: &str = "1.3.6.1.4.1.99999";
const COMMUNITY: &str = "rustman-private-fixture";

struct Table {
    values: OidTable<Value>,
    calls: Arc<AtomicUsize>,
}
impl MibHandler for Table {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(self
                .values
                .get(oid)
                .cloned()
                .map_or(GetResult::NoSuchObject, GetResult::Value))
        })
    }
    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let next = self.values.get_next(oid);
            if next.is_some_and(|(oid, _)| oid.to_string() == format!("{ROOT}.3.17")) {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Ok(next
                .map_or(GetNextResult::EndOfMibView, |(key, value)| {
                    GetNextResult::Value(VarBind::new(key.clone(), value.clone()))
                }))
        })
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(20), qualify()).await?
}

#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn qualify() -> Result<()> {
    let output = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .canonicalize()?
        .join(format!("snmp-adapter-{}", std::process::id()));
    if !output.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped evidence required".into());
    }
    std::fs::create_dir(&output)?;
    let calls = Arc::new(AtomicUsize::new(0));
    let mut table = OidTable::new();
    for index in 1..=40_u64 {
        table.insert(
            format!("{ROOT}.1.{index}").parse()?,
            Value::Counter64(u64::MAX - index),
        );
    }
    for index in 1..=64 {
        table.insert(
            format!("{ROOT}.2.{index}").parse()?,
            Value::OctetString(vec![255; 2000].into()),
        );
    }
    for index in 1..=32 {
        table.insert(format!("{ROOT}.3.{index}").parse()?, Value::Integer(index));
    }
    let agent = Arc::new(
        Agent::builder()
            .bind("127.0.0.1:0")
            .community(COMMUNITY)
            .handler(
                ROOT.parse()?,
                Arc::new(Table {
                    values: table,
                    calls: calls.clone(),
                }),
            )
            .without_builtin_handlers()
            .allow_all_access()
            .decode_config(DecodeConfig::STRICT)
            .max_concurrent_requests(Some(8))
            .max_message_size(8192)
            .build()
            .await?,
    );
    let address = agent.local_addr();
    let task = tokio::spawn({
        let agent = agent.clone();
        async move { agent.run().await }
    });
    let config = SnmpConnection {
        host: "127.0.0.1".into(),
        port: address.port(),
        community: COMMUNITY.into(),
        timeout_ms: 1000,
    };
    assert!(!format!("{config:?}").contains(COMMUNITY));
    let mut client = SnmpSession::connect(&config).await?;
    let first = format!("{ROOT}.1.1");
    let get = SnmpCommand::Get {
        oids: vec![first.clone(), format!("{ROOT}.9.0")],
    };
    let reply = client.execute(&get).await?;
    assert_eq!(reply.completion, SnmpCompletion::Complete);
    assert_eq!(reply.bindings[0].value, DataValue::Unsigned(u64::MAX - 1));
    assert_eq!(reply.bindings[1].kind, SnmpValueKind::NoSuchObject);
    assert!(reply.bindings[0].received_unix_ms > 0);
    let next = client
        .execute(&SnmpCommand::GetNext {
            oids: vec![first.clone()],
        })
        .await?;
    assert_eq!(next.bindings[0].oid, format!("{ROOT}.1.2"));
    let bulk = client
        .execute(&SnmpCommand::GetBulk {
            oids: vec![format!("{ROOT}.1")],
            repetitions: 3,
        })
        .await?;
    assert_eq!(bulk.bindings.len(), 3);
    let walk = |group, rows, pages| SnmpCommand::Walk {
        root: format!("{ROOT}.{group}"),
        rows,
        pages,
    };
    let complete = client.execute(&walk(1, 64, 8)).await?;
    assert_eq!(complete.completion, SnmpCompletion::Complete);
    assert_eq!(complete.bindings.len(), 40);
    assert_eq!(complete.pages, 3);
    std::fs::write(
        output.join("observed.json"),
        serde_json::to_vec_pretty(&complete)?,
    )?;
    let rows = client.execute(&walk(1, 4, 8)).await?;
    assert_eq!(rows.completion, SnmpCompletion::RowLimit);
    assert_eq!(rows.bindings.len(), 4);
    let pages = client.execute(&walk(1, 64, 1)).await?;
    assert_eq!(pages.completion, SnmpCompletion::PageLimit);
    assert_eq!(pages.bindings.len(), 16);
    let bytes = client.execute(&walk(2, 512, 64)).await?;
    assert_eq!(bytes.completion, SnmpCompletion::ByteLimit);
    assert!(serde_json::to_vec(&bytes)?.len() < MAX_REPLY_BYTES);
    assert_ne!(bytes.bindings.len(), 0);
    let before = calls.load(Ordering::Relaxed);
    assert!(client.execute(&walk(1, 0, 8)).await.is_err());
    assert!(client
        .execute(&SnmpCommand::Get {
            oids: vec!["bad.oid".into()]
        })
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::Relaxed), before);
    let mut short = SnmpSession::connect(&SnmpConnection {
        timeout_ms: 100,
        ..config.clone()
    })
    .await?;
    let partial = short.execute(&walk(3, 64, 8)).await?;
    assert_eq!(partial.completion, SnmpCompletion::Timeout);
    assert_eq!(partial.bindings.len(), 16);
    short.disconnect().await;
    client.disconnect().await;
    assert!(client.execute(&get).await.is_err());
    let wrong = SnmpConnection {
        community: "wrong-sentinel-community".into(),
        ..config.clone()
    };
    let mut denied = SnmpSession::connect(&wrong).await?;
    let message = denied.execute(&get).await.unwrap_err();
    assert!(!message.contains(&wrong.community));
    denied.disconnect().await;
    for mode in 0..3 {
        encoded_peer(mode).await?;
    }
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    let mut cancel = SnmpSession::connect(&SnmpConnection {
        port: silent.local_addr()?.port(),
        ..config
    })
    .await?;
    assert!(timeout(Duration::from_millis(20), cancel.execute(&get))
        .await
        .is_err());
    let mut data = vec![0; 65_507];
    let (_, local) = timeout(Duration::from_secs(1), silent.recv_from(&mut data)).await??;
    assert!(
        timeout(Duration::from_millis(80), silent.recv_from(&mut data))
            .await
            .is_err()
    );
    cancel.disconnect().await;
    drop(UdpSocket::bind(local).await?);
    agent.cancel();
    timeout(Duration::from_secs(2), task).await???;
    drop(agent);
    drop(UdpSocket::bind(address).await?);
    std::fs::write(output.join("result.txt"), "PASS: real v2c read adapter with exact typed values/missing OIDs, finite complete/row/page/byte/deadline walks and partial observations, local validation before traffic, wrong community without secret diagnostics, upstream-encoded duplicate OID/shape rejection, cancellation/no replay, shutdown and port release. No v3, SET, device or native GUI claim.\n")?;
    println!("PASS: {}", output.display());
    Ok(())
}

async fn encoded_peer(mode: u8) -> Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let address = socket.local_addr()?;
    let task = tokio::spawn(async move {
        let mut data = vec![0; 65_507];
        let (size, peer) = socket.recv_from(&mut data).await?;
        let message = Message::decode(data[..size].to_vec().into(), DecodeConfig::STRICT)?.value;
        let id = message.pdu().ok_or("Missing PDU")?.request_id();
        let oid: Oid = if mode == 2 {
            "1.3.6.1".parse()?
        } else {
            format!("{ROOT}.1.1").parse()?
        };
        let bindings = vec![
            VarBind::new(oid.clone(), Value::Integer(7)),
            VarBind::new(oid, Value::Integer(8)),
        ];
        let reply =
            CommunityMessage::v2c(COMMUNITY, ResponsePdu::success(Version::V2c, id, bindings)?)?
                .encode()?;
        socket.send_to(&reply, peer).await?;
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    });
    let mut session = SnmpSession::connect(&SnmpConnection {
        host: "127.0.0.1".into(),
        port: address.port(),
        community: COMMUNITY.into(),
        timeout_ms: 500,
    })
    .await?;
    if mode != 0 {
        let reply = session
            .execute(&SnmpCommand::Walk {
                root: format!("{ROOT}.1"),
                rows: 64,
                pages: 8,
            })
            .await?;
        assert_eq!(reply.completion, SnmpCompletion::Rejected);
        assert_eq!(reply.bindings.len(), usize::from(mode != 2));
    } else {
        assert!(session
            .execute(&SnmpCommand::Get {
                oids: vec![format!("{ROOT}.1.1")]
            })
            .await
            .is_err());
    }
    session.disconnect().await;
    task.await??;
    drop(UdpSocket::bind(address).await?);
    Ok(())
}
