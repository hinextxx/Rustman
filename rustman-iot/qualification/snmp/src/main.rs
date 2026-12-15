//! Finite upstream-only UDP client/agent qualification, not device conformance.
use async_snmp::{
    Agent, Auth, Client, DecodeConfig, Oid, ResponseShapePolicy, Retry, UdpTransport, Value,
    VarBind, WalkMethod, WalkOptions,
    handler::{
        BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
    },
    oid,
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{net::UdpSocket, time::timeout};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
struct ReadOnlyTable(OidTable<Value>);
impl MibHandler for ReadOnlyTable {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(self
                .0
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
                .get_next(oid)
                .map(|(key, value)| GetNextResult::Value(VarBind::new(key.clone(), value.clone())))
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
        return Err("Volume-scoped acceptance root required".into());
    }
    let output = root.join(format!("snmp-upstream-{}", std::process::id()));
    std::fs::create_dir(&output)?;
    let base = oid!(1, 3, 6, 1, 4, 1, 99999);
    let first = oid!(1, 3, 6, 1, 4, 1, 99999, 1, 0);
    let second = oid!(1, 3, 6, 1, 4, 1, 99999, 2, 0);
    let missing = oid!(1, 3, 6, 1, 4, 1, 99999, 9, 0);
    let mut table = OidTable::new();
    table.insert(first.clone(), Value::Counter64(u64::MAX));
    table.insert(
        second.clone(),
        Value::OctetString(vec![0, 255, 128, 42].into()),
    );
    let agent = Arc::new(
        Agent::builder()
            .bind("127.0.0.1:0")
            .community(b"rustman-fixture")
            .handler(base.clone(), Arc::new(ReadOnlyTable(table)))
            .decode_config(DecodeConfig::STRICT)
            .max_message_size(4096)
            .max_concurrent_requests(Some(8))
            .without_builtin_handlers()
            .allow_all_access()
            .build()
            .await?,
    );
    let address = agent.local_addr();
    let task = tokio::spawn({
        let agent = agent.clone();
        async move { agent.run().await }
    });
    let transport = UdpTransport::builder()
        .bind("127.0.0.1:0")
        .max_message_size(4096)
        .receive_capacity(4096)
        .send_capacity(4096)
        .build()
        .await?;
    let local = transport.local_addr();
    let control = transport.control();
    let client = Client::builder(address, Auth::v2c("rustman-fixture"))
        .decode_config(DecodeConfig::STRICT)
        .response_shape_policy(ResponseShapePolicy::Strict)
        .strict_source(true)
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(200))
        .walk_options(WalkOptions {
            max_repetitions: 2,
            result_limit: Some(8),
            ..Default::default()
        })
        .build_with(&transport)
        .await?;
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX)
    );
    let mixed = client.get_many(&[first.clone(), missing.clone()]).await?;
    assert_eq!(mixed.varbinds.len(), 2);
    assert_eq!(mixed.varbinds[1].value, Value::NoSuchObject);
    assert_eq!(client.get_next(&first).await?.single().unwrap().oid, second);
    assert_eq!(
        client.get_next(&second).await?.single().unwrap().value,
        Value::EndOfMibView
    );
    let bulk = client.get_bulk(std::slice::from_ref(&base), 0, 4).await?;
    assert_eq!(bulk[0].value, Value::Counter64(u64::MAX));
    assert!(
        bulk[2..]
            .iter()
            .all(|binding| binding.value == Value::EndOfMibView)
    );
    for method in [WalkMethod::GetNext, WalkMethod::GetBulk] {
        let mut walk = client.walk_with(
            base.clone(),
            WalkOptions {
                method,
                result_limit: Some(8),
                max_repetitions: 2,
                ..Default::default()
            },
        )?;
        let mut values = Vec::new();
        while let Some(value) = walk.next().await {
            values.push(value?);
        }
        assert_eq!(values.len(), 2);
        assert_eq!(
            values[1].value,
            Value::OctetString(vec![0, 255, 128, 42].into())
        );
    }
    let mut limited = client.walk_with(
        base.clone(),
        WalkOptions {
            result_limit: Some(1),
            ..Default::default()
        },
    )?;
    assert!(limited.next().await.unwrap().is_ok());
    assert!(
        limited.next().await.unwrap().is_err(),
        "A limited walk must not imply complete traversal"
    );
    assert!(limited.next().await.is_none());
    drop(limited);
    let denied = client.set(&first, Value::Counter64(7)).await;
    assert!(
        denied.is_err(),
        "Default upstream handler must deny remote writes"
    );
    assert_eq!(
        client.get(&first).await?.single().unwrap().value,
        Value::Counter64(u64::MAX)
    );
    let wrong = Client::builder(address, Auth::v2c("wrong-fixture"))
        .strict_source(true)
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(80))
        .build_with(&transport)
        .await?;
    assert!(wrong.get(&first).await.is_err());
    drop(wrong);
    let injector = UdpSocket::bind("127.0.0.1:0").await?;
    for malformed in [
        &b"not-snmp"[..],
        &[0x30, 0x82, 0xff, 0xff][..],
        &[0x30, 0][..],
    ] {
        injector.send_to(malformed, address).await?;
    }
    assert!(client.get(&first).await?.single().is_some());
    let silent = UdpSocket::bind("127.0.0.1:0").await?;
    let pending = Client::builder(silent.local_addr()?, Auth::v2c("rustman-fixture"))
        .strict_source(true)
        .retry(Retry::none())
        .request_timeout(Duration::from_millis(500))
        .build_with(&transport)
        .await?;
    assert!(
        timeout(Duration::from_millis(20), pending.get(&first))
            .await
            .is_err()
    );
    let mut datagram = [0u8; 4096];
    timeout(Duration::from_secs(1), silent.recv_from(&mut datagram)).await??;
    assert!(
        timeout(Duration::from_millis(80), silent.recv_from(&mut datagram))
            .await
            .is_err(),
        "No retry after cancellation"
    );
    drop(pending);
    assert!(client.get(&first).await?.single().is_some());
    control.shutdown().await;
    assert!(
        client.get(&first).await.is_err(),
        "Closed endpoint cannot send"
    );
    drop(client);
    drop(control);
    drop(transport);
    agent.cancel();
    timeout(Duration::from_secs(1), task).await???;
    assert_eq!(agent.active_request_count(), 0);
    drop(agent);
    drop(
        UdpSocket::bind(local)
            .await
            .map_err(|error| format!("Client socket release: {error}"))?,
    );
    drop(
        UdpSocket::bind(address)
            .await
            .map_err(|error| format!("Agent socket release: {error}"))?,
    );
    std::fs::write(
        output.join("result.txt"),
        "PASS: unchanged async-snmp 0.18.1 UDP v2c GET/GETNEXT/GETBULK, mixed missing OID, exact Counter64/binary values, finite walks/end/limit, denied SET, wrong community, malformed datagram recovery, cancellation/no replay, owned endpoint/agent shutdown and UDP rebind. Loopback only; no v3/notification/device qualification.\n",
    )?;
    println!("PASS: {}", output.display());
    Ok(())
}
