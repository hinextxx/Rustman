//! Finite public-API agent and notification qualification; no product listener.
use async_snmp::{
    Agent, Auth, Client, DecodeConfig, NotificationSinkId, Oid, Retry, SecurityLevel, UdpTransport,
    Value, VarBind, Version,
    agent::{SecurityModel, SinkStatus},
    handler::{
        BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
    },
    notification::{InformAckOutcome, NotificationAcceptance, NotificationReceiver},
    oid,
};
use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const COMMUNITY: &str = "rustman-agent-qualification";
struct Values(RwLock<OidTable<Value>>);
impl MibHandler for Values {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(self
                .0
                .read()
                .unwrap()
                .get(oid)
                .cloned()
                .map(GetResult::Value)
                .unwrap_or(GetResult::NoSuchObject))
        })
    }
    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            Ok(self
                .0
                .read()
                .unwrap()
                .get_next(oid)
                .map(|(oid, value)| GetNextResult::Value(VarBind::new(oid.clone(), value.clone())))
                .unwrap_or(GetNextResult::EndOfMibView))
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(20), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?;
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped evidence required".into());
    }
    let output = root.join(format!("snmp-agent-notifications-{}", std::process::id()));
    std::fs::create_dir(&output)?;
    let subtree = oid!(1, 3, 6, 1, 4, 1, 99999);
    let first = oid!(1, 3, 6, 1, 4, 1, 99999, 1);
    let last = oid!(1, 3, 6, 1, 4, 1, 99999, 2);
    let missing = oid!(1, 3, 6, 1, 4, 1, 99999, 3);
    let mut table = OidTable::new();
    table.insert(first.clone(), Value::Counter64(u64::MAX));
    table.insert(
        last.clone(),
        Value::OctetString(vec![0, 255, 128, 42].into()),
    );
    let values = Arc::new(Values(RwLock::new(table)));
    let receiver = NotificationReceiver::builder()
        .bind("127.0.0.1:0")
        .community(COMMUNITY)
        .decode_config(DecodeConfig::STRICT)
        .max_message_size(8192)
        .response_send_timeout(Duration::from_millis(200))
        .acceptance_policy(|notification| {
            if notification.version == Version::V2c
                && notification.source.ip().is_loopback()
                && notification.varbinds.len() <= 16
            {
                NotificationAcceptance::Accept
            } else {
                NotificationAcceptance::Reject
            }
        })
        .build()
        .await?;
    let receive_address = receiver.local_addr();
    let agent = Arc::new(
        Agent::builder()
            .bind("127.0.0.1:0")
            .community(COMMUNITY)
            .handler(subtree.clone(), values.clone())
            .without_builtin_handlers()
            .decode_config(DecodeConfig::STRICT)
            .max_message_size(8192)
            .max_concurrent_requests(Some(8))
            .vacm(|v| {
                v.group(COMMUNITY, SecurityModel::V2c, "readers")
                    .access(
                        "readers",
                        SecurityModel::V2c,
                        SecurityLevel::NoAuthNoPriv,
                        |a| a.read_view("configured").notify_view("notifications"),
                    )
                    .view("configured", |v| v.include(subtree.clone()))
                    .view("notifications", |v| {
                        v.include(subtree.clone())
                            .include(async_snmp::notification::oids::sys_uptime())
                            .include(async_snmp::notification::oids::snmp_trap_oid())
                    })
            })
            .trap_sink(
                NotificationSinkId::new("fixture")?,
                receive_address.to_string(),
                Auth::v2c(COMMUNITY),
            )
            .inform_timeout(Duration::from_millis(200))
            .inform_retry(Retry::none())
            .trap_send_timeout(Duration::from_millis(200))
            .build()
            .await?,
    );
    let address = agent.local_addr();
    let agent_task = tokio::spawn({
        let agent = agent.clone();
        async move { agent.run().await }
    });
    let transport = UdpTransport::builder().bind("127.0.0.1:0").build().await?;
    let client_address = transport.local_addr();
    let control = transport.control();
    let client = Client::builder(address, Auth::v2c(COMMUNITY))
        .retry(Retry::none())
        .strict_source(true)
        .decode_config(DecodeConfig::STRICT)
        .request_timeout(Duration::from_millis(200))
        .build_with(&transport)
        .await?;
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX)
    );
    values
        .0
        .write()
        .unwrap()
        .insert(first.clone(), Value::Counter64(u64::MAX - 1));
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX - 1)
    );
    assert_eq!(
        client.get(&missing).await?.single().unwrap().value,
        Value::NoSuchObject
    );
    assert!(client.set(&first, Value::Counter64(0)).await.is_err());
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX - 1)
    );
    assert_eq!(
        client.get_next(&last).await?.single().unwrap().value,
        Value::EndOfMibView
    );
    let wrong = Client::builder(address, Auth::v2c("wrong-community"))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(100))
        .build_with(&transport)
        .await?;
    assert!(wrong.get(&first).await.is_err());
    drop(wrong);
    let v1 = Client::builder(address, Auth::v1(COMMUNITY))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(100))
        .build_with(&transport)
        .await?;
    assert!(v1.get(&last).await.is_err(), "V2c-only VACM must deny v1");
    drop(v1);
    println!("Agent read-only access and manual value update passed");

    let event_oid = oid!(1, 3, 6, 1, 4, 1, 99999, 99);
    let bindings = vec![VarBind::new(
        last.clone(),
        Value::OctetString(vec![0, 255, 128, 42].into()),
    )];
    let sent = agent.send_trap(&event_oid, 120, bindings.clone()).await;
    assert_eq!(sent.sinks().len(), 1);
    assert!(matches!(sent.sinks()[0].status, SinkStatus::Succeeded));
    let received = timeout(Duration::from_secs(1), receiver.recv()).await??;
    assert_eq!(received.source.ip(), address.ip());
    let trap_source = received.source;
    assert_eq!(received.notification.trap_oid()?, event_oid);
    assert_eq!(received.notification.varbinds(), bindings);
    assert_eq!(received.notification.uptime(), 120);
    assert!(
        received.inform_ack.is_none(),
        "Trap send is not a receipt acknowledgement"
    );
    let (sent, received) = tokio::join!(
        agent.send_inform(&event_oid, 121, bindings.clone()),
        timeout(Duration::from_secs(1), receiver.recv())
    );
    assert!(matches!(sent.sinks()[0].status, SinkStatus::Succeeded));
    let received = received??;
    assert_eq!(received.source.ip(), address.ip());
    let inform_source = received.source;
    assert!(received.notification.is_confirmed());
    assert!(matches!(received.inform_ack, Some(InformAckOutcome::Sent)));
    println!("Trap source and inform acknowledgement passed");

    // Wrong credentials and malformed datagrams must not appear as accepted events.
    let wrong = Client::builder(receive_address, Auth::v2c("wrong-community"))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(100))
        .build_with(&transport)
        .await?;
    let (result, accepted) = tokio::join!(
        wrong.send_inform(&event_oid, 122, vec![]),
        timeout(Duration::from_millis(200), receiver.recv())
    );
    assert!(result.is_err());
    assert!(accepted.is_err());
    drop(wrong);
    let malformed = UdpSocket::bind("127.0.0.1:0").await?;
    for packet in [&[0][..], &[0x30, 0x81, 0xff][..], &[0xff; 32][..]] {
        malformed.send_to(packet, receive_address).await?;
    }
    let sent = agent.send_trap(&event_oid, 123, vec![]).await;
    assert!(matches!(sent.sinks()[0].status, SinkStatus::Succeeded));
    assert_eq!(
        timeout(Duration::from_secs(1), receiver.recv())
            .await??
            .notification
            .uptime(),
        123
    );
    drop(malformed);

    // Cancel an unacknowledged inform before its deadline; no hidden resend follows.
    let blackhole = UdpSocket::bind("127.0.0.1:0").await?;
    let silent = Client::builder(blackhole.local_addr()?, Auth::v2c(COMMUNITY))
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(100))
        .build_with(&transport)
        .await?;
    let mut bytes = [0; 8192];
    {
        let inform = silent.send_inform(&event_oid, 124, vec![]);
        tokio::pin!(inform);
        tokio::select! { biased;
            result = &mut inform => panic!("Inform completed without acknowledgement: {result:?}"),
            packet = blackhole.recv_from(&mut bytes) => { packet?; }
        }
    }
    assert!(
        timeout(Duration::from_millis(250), blackhole.recv_from(&mut bytes))
            .await
            .is_err()
    );
    drop(silent);
    drop(blackhole);
    agent.cancel();
    agent_task.await??;
    drop(agent);
    drop(values);
    drop(client);
    drop(transport);
    control.shutdown().await;
    drop(control);
    drop(receiver);
    for address in [
        address,
        receive_address,
        client_address,
        trap_source,
        inform_source,
    ] {
        println!("Checking release of {address}");
        timeout(Duration::from_secs(1), async {
            loop {
                match UdpSocket::bind(address).await {
                    Ok(socket) => {
                        drop(socket);
                        return Ok::<(), std::io::Error>(());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                        tokio::time::sleep(Duration::from_millis(10)).await
                    }
                    Err(error) => return Err(error),
                }
            }
        })
        .await??;
    }
    std::fs::write(
        output.join("result.txt"),
        "PASS: v2c-only read view, manual runtime value update, exact/binary/missing/protected bindings, trap source/no ack, inform ack, wrong community, malformed recovery, canceled inform/no resend, shutdown/rebind. Internal loopback only; no v3, SET, MIB or external-device qualification.\n",
    )?;
    std::fs::write(
        output.join("source-addresses.txt"),
        format!(
            "Agent read listener: {address}\nObserved trap source: {trap_source}\nObserved inform source: {inform_source}\nNotification sources are observed datagram addresses, not promised to equal the read listener or remain stable.\n"
        ),
    )?;
    println!("{}", output.display());
    Ok(())
}
