//! Real-peer application lifecycle acceptance, not a synthetic connector or unit case.
use super::*;
use crate::draft;
use rustman_application::redis::{
    RedisPubSubService, RedisService, RedisSubscriptionClient, RedisSubscriptionInbox,
};

#[derive(Default)]
struct Checks(Vec<&'static str>);
impl Checks {
    fn push(&mut self, label: &'static str) {
        println!("Passed: {label}");
        self.0.push(label);
    }
}

async fn subscribe(
    service: &RedisPubSubService,
    endpoint: &str,
    channel: &[u8],
) -> Result<(RedisSubscriptionClient, RedisSubscriptionInbox), Error> {
    Ok(service
        .subscribe(
            config(endpoint, 1500),
            RedisSubscriptionBinding::Exact(channel.to_vec()),
            CancellationToken::new(),
        )
        .await?)
}

async fn next(inbox: &mut RedisSubscriptionInbox) -> Result<Option<RedisPush>, Error> {
    Ok(tokio::time::timeout(DEADLINE, inbox.recv()).await?)
}

async fn abandoned_admission(drop_caller: bool) -> Result<(), Error> {
    let service = RedisPubSubService::new(RedisPubSubAdapter);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (accepted, observed) = tokio::sync::oneshot::channel();
    let socket = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let (mut stream, _) = listener.accept().await?;
        let _ = accepted.send(());
        let mut bytes = Vec::new();
        tokio::time::timeout(DEADLINE, stream.read_to_end(&mut bytes)).await??;
        Ok::<_, Error>(())
    });
    let owner = service.clone();
    let task = tokio::spawn(async move {
        owner
            .subscribe(
                config(&format!("redis://{address}/0"), 3000),
                RedisSubscriptionBinding::Exact(b"never ready".to_vec()),
                CancellationToken::new(),
            )
            .await
    });
    observed.await?;
    if drop_caller {
        task.abort();
    }
    tokio::time::timeout(DEADLINE, service.shutdown()).await??;
    if drop_caller {
        assert!(matches!(task.await, Err(error) if error.is_cancelled()));
    } else {
        assert!(matches!(task.await?, Err(RedisError::Cancelled)));
    }
    socket.await??;
    service.shutdown().await?;
    Ok(())
}

pub(super) async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut peer, peer_driver) = fixture(endpoint, pid).await?;
    let service = RedisPubSubService::new(RedisPubSubAdapter);
    let reads = RedisService::new(RedisAdapter);
    let read = reads
        .connect(config(endpoint, 1000), CancellationToken::new())
        .await?;
    let mut checks = Checks::default();
    let (draft, context) = draft::qualify(&root, endpoint).await?;
    let (prepared, mut prepared_inbox) = service
        .subscribe_definition(&draft, &context, CancellationToken::new())
        .await?;
    publish(&mut peer, b"app:pubsub\0\xff", b"prepared exact bytes").await?;
    let prepared_push = next(&mut prepared_inbox)
        .await?
        .ok_or("Missing prepared push")?;
    assert_eq!(prepared_push.channel, b"app:pubsub\0\xff");
    assert_eq!(prepared_push.payload, b"prepared exact bytes");
    assert!(prepared.accepts(&prepared_push));
    prepared.unsubscribe(CancellationToken::new()).await?;
    checks.push("Real Turso save/reopen and exchange retain inactive authoring only; explicit resolved Hex subscription reaches the official peer");
    pause(&mut peer).await?;
    assert!(matches!(
        read.read(RedisRead::Ping, CancellationToken::new())
            .await?
            .reply,
        RedisReply::Value(RedisValue::Simple(_))
    ));
    checks.push("The configured read deadline permits a 600 ms response instead of inheriting an unrelated 500 ms upstream default");
    let (client, mut inbox) = subscribe(&service, endpoint, b"app:pubsub").await?;
    println!("Application subscription acknowledged");
    publish(&mut peer, b"app:pubsub", &[0, 255, 10]).await?;
    let received = next(&mut inbox).await?.ok_or("Missing push")?;
    assert_eq!(received.payload, vec![0, 255, 10]);
    assert_eq!(received.session_id, client.id());
    assert!(client.accepts(&received));
    assert_eq!(
        client.binding(),
        &RedisSubscriptionBinding::Exact(b"app:pubsub".to_vec())
    );
    publish(&mut peer, b"app:pubsub", b"queued before removal").await?;
    pause(&mut peer).await?;
    let removing = client.clone();
    let removal = tokio::spawn(async move { removing.unsubscribe(CancellationToken::new()).await });
    wait_for(|| !client.accepts(&received)).await?;
    assert_eq!(next(&mut inbox).await?, None);
    // Reading the fenced inbox must not prematurely drop the driver's removal acknowledgement.
    let removed = removal.await?;
    println!(
        "Removal result: {removed:?}; state: {:?}",
        *client.state().borrow()
    );
    removed?;
    assert_eq!(*client.state().borrow(), RedisState::Closed(None));
    assert_eq!(publish(&mut peer, b"app:pubsub", b"removed").await?, 0);
    assert!(matches!(
        read.read(RedisRead::Ping, CancellationToken::new())
            .await?
            .reply,
        RedisReply::Value(RedisValue::Simple(_))
    ));
    checks.push("Delivery fence starts before unsubscribe ACK; draining a fenced inbox does not interrupt removal or the independent read client");

    let (replacement, mut replacement_inbox) = subscribe(&service, endpoint, b"app:pubsub").await?;
    assert_ne!(replacement.id(), client.id());
    assert!(!replacement.accepts(&received));
    publish(&mut peer, b"app:pubsub", b"replacement").await?;
    let fresh = next(&mut replacement_inbox)
        .await?
        .ok_or("Missing replacement push")?;
    assert!(replacement.accepts(&fresh));
    assert!(!client.accepts(&fresh));
    replacement.close().await?;
    assert_eq!(next(&mut replacement_inbox).await?, None);
    checks.push(
        "Replacement and closed clients reject each other's messages by exact immutable identity",
    );

    let (dropped, mut receiving) = subscribe(&service, endpoint, b"app:drop-client").await?;
    let state = dropped.state();
    let wait = tokio::spawn(async move { receiving.recv().await });
    drop(dropped);
    assert_eq!(tokio::time::timeout(DEADLINE, wait).await??, None);
    closed(state).await?;
    assert_eq!(publish(&mut peer, b"app:drop-client", b"none").await?, 0);
    let (retained, dropped) = subscribe(&service, endpoint, b"app:drop-inbox").await?;
    drop(dropped);
    closed(retained.state()).await?;
    retained.close().await?;
    assert_eq!(publish(&mut peer, b"app:drop-inbox", b"none").await?, 0);
    checks.push("A pending receive does not retain client ownership; either final client drop or inbox drop closes the subscription");

    let (slow, mut inbox) = subscribe(&service, endpoint, b"app:slow").await?;
    for _ in 0..=MAX_REDIS_PUSHES {
        publish(&mut peer, b"app:slow", b"not durable").await?;
    }
    assert_eq!(
        closed(slow.state()).await?,
        RedisState::Closed(Some(RedisError::PushOverflow))
    );
    assert_eq!(next(&mut inbox).await?, None);
    assert_eq!(publish(&mut peer, b"app:slow", b"closed").await?, 0);
    slow.close().await?;
    checks.push("Overflow remains visible in state while the application discards buffered terminal-session messages");

    let (cancelled, mut inbox) = subscribe(&service, endpoint, b"app:cancelled").await?;
    pause(&mut peer).await?;
    let active = cancelled.clone();
    let token = CancellationToken::new();
    let cancel = token.clone();
    let task = tokio::spawn(async move { active.unsubscribe(token).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    cancel.cancel();
    assert_eq!(task.await?, Err(RedisError::Cancelled));
    closed(cancelled.state()).await?;
    assert_eq!(next(&mut inbox).await?, None);
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert_eq!(publish(&mut peer, b"app:cancelled", b"none").await?, 0);
    checks.push("Admitted removal cancellation closes its lease and never replays");

    let temporary = RedisPubSubService::new(RedisPubSubAdapter);
    let (client, mut inbox) = subscribe(&temporary, endpoint, b"app:service-drop").await?;
    drop(temporary);
    closed(client.state()).await?;
    assert_eq!(next(&mut inbox).await?, None);
    client.close().await?;
    assert_eq!(publish(&mut peer, b"app:service-drop", b"none").await?, 0);
    checks.push(
        "Dropping the application service revokes retained clients without relying on GUI teardown",
    );

    let (shutdown_client, mut shutdown_inbox) =
        subscribe(&service, endpoint, b"app:shutdown").await?;
    publish(&mut peer, b"app:shutdown", b"queued before shutdown").await?;
    service.shutdown().await?;
    closed(shutdown_client.state()).await?;
    assert_eq!(next(&mut shutdown_inbox).await?, None);
    assert_eq!(publish(&mut peer, b"app:shutdown", b"none").await?, 0);
    assert!(matches!(
        service
            .subscribe(
                config(endpoint, 1000),
                RedisSubscriptionBinding::Exact(vec![]),
                CancellationToken::new()
            )
            .await,
        Err(RedisError::Closed)
    ));
    assert!(matches!(
        read.read(RedisRead::Ping, CancellationToken::new())
            .await?
            .reply,
        RedisReply::Value(RedisValue::Simple(_))
    ));
    service.shutdown().await?;
    reads.shutdown().await?;
    peer_driver.close().await;
    drop(peer);
    checks.push("Terminal shutdown drains retained clients, discards buffered messages and rejects admission without stopping independent reads");

    abandoned_admission(true).await?;
    abandoned_admission(false).await?;
    checks.push("The shutdown barrier awaits both abandoned callers and active unresponsive subscribe handshakes through socket EOF");

    let restarted = RedisPubSubService::new(RedisPubSubAdapter);
    let (lost, mut inbox) = subscribe(&restarted, endpoint, b"app:restart").await?;
    std::fs::write(root.join("stop-peer"), b"restart official fixture\n")?;
    wait_for(|| root.join("peer-restarted").exists()).await?;
    closed(lost.state()).await?;
    assert_eq!(next(&mut inbox).await?, None);
    assert_eq!(
        lost.unsubscribe(CancellationToken::new()).await,
        Err(RedisError::Closed)
    );
    let (fresh, _) = subscribe(&restarted, endpoint, b"app:restart").await?;
    assert_ne!(lost.id(), fresh.id());
    restarted.shutdown().await?;
    checks.push(
        "Peer loss terminates inbox authority; explicit replacement is a fresh application session",
    );
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "checks":checks.0, "scope":"Owned application and real-Turso authoring against official peer, not native GUI acceptance",
            "cleanup":"acknowledged", "replay":false, "subscription_database_isolation":false
        }))?,
    )?;
    Ok(())
}
