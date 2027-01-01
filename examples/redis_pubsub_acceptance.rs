//! Finite owned PubSub adapter acceptance against the authorized official fixture.
use redis::{aio::MultiplexedConnection, AsyncConnectionConfig};
use rustman_application::protocol::redis::{pubsub::*, *};
use rustman_network::redis::{RedisAdapter, RedisPubSubAdapter};
use serde_json::json;
use std::{path::PathBuf, time::Duration};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

type Error = Box<dyn std::error::Error + Send + Sync>;
const DEADLINE: Duration = Duration::from_secs(4);
#[path = "support/redis_pubsub_application.rs"]
mod application;
#[path = "support/redis_pubsub_draft.rs"]
mod draft;
#[path = "support/redis_publish_acceptance.rs"]
mod publication;
#[path = "support/redis_write_acceptance.rs"]
mod write;

struct Driver(Option<tokio::task::JoinHandle<()>>);
impl Driver {
    async fn close(mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
            let _ = task.await;
        }
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

fn config(endpoint: &str, timeout_ms: u32) -> RedisConfig {
    RedisConfig {
        security: None,
        endpoint: endpoint.into(),
        timeout_ms,
    }
}

async fn fixture(endpoint: &str, pid: u32) -> Result<(MultiplexedConnection, Driver), Error> {
    let stream = tokio::net::TcpStream::connect(config(endpoint, 2000).address()?).await?;
    let client = redis::Client::open(endpoint)?;
    let (mut connection, driver) = MultiplexedConnection::new_with_config(
        client.get_connection_info().redis_settings(),
        stream,
        AsyncConnectionConfig::new().set_response_timeout(Some(Duration::from_secs(2))),
    )
    .await?;
    let driver = Driver(Some(tokio::spawn(driver)));
    let info: String = redis::cmd("INFO")
        .arg("server")
        .query_async(&mut connection)
        .await?;
    assert!(info
        .lines()
        .any(|line| line.trim() == format!("process_id:{pid}")));
    Ok((connection, driver))
}

async fn subscribe(
    endpoint: &str,
    binding: RedisSubscriptionBinding,
) -> Result<RedisSubscriptionConnection, Error> {
    Ok(RedisPubSubAdapter
        .subscribe(config(endpoint, 1000), binding, CancellationToken::new())
        .await?)
}

async fn exact(endpoint: &str, channel: &[u8]) -> Result<RedisSubscriptionConnection, Error> {
    subscribe(endpoint, RedisSubscriptionBinding::Exact(channel.to_vec())).await
}

async fn publish(
    fixture: &mut MultiplexedConnection,
    channel: &[u8],
    payload: &[u8],
) -> Result<i64, Error> {
    Ok(redis::cmd("PUBLISH")
        .arg(channel)
        .arg(payload)
        .query_async(fixture)
        .await?)
}

async fn message(subscription: &mut RedisSubscriptionConnection) -> Result<RedisPush, Error> {
    let message = tokio::time::timeout(DEADLINE, subscription.messages.recv())
        .await?
        .ok_or("Subscription ended")?;
    assert_eq!(message.session_id, subscription.session.id());
    Ok(message)
}

async fn closed(mut state: watch::Receiver<RedisState>) -> Result<RedisState, Error> {
    let state = tokio::time::timeout(
        DEADLINE,
        state.wait_for(|s| matches!(s, RedisState::Closed(_))),
    )
    .await??
    .clone();
    Ok(state)
}

async fn wait_for(mut ready: impl FnMut() -> bool) -> Result<(), Error> {
    tokio::time::timeout(DEADLINE, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}

async fn pause(fixture: &mut MultiplexedConnection) -> Result<(), Error> {
    let _: () = redis::cmd("CLIENT")
        .arg("PAUSE")
        .arg(600)
        .arg("ALL")
        .query_async(fixture)
        .await?;
    Ok(())
}

async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut peer, peer_driver) = fixture(endpoint, pid).await?;
    let mut checks = Vec::new();
    assert!(
        RedisSubscriptionBinding::Pattern(vec![0; MAX_REDIS_KEY + 1])
            .validate()
            .is_err()
    );
    let token = CancellationToken::new();
    token.cancel();
    assert!(matches!(
        RedisPubSubAdapter
            .subscribe(
                config(endpoint, 1000),
                RedisSubscriptionBinding::Exact(vec![]),
                token
            )
            .await,
        Err(RedisError::Cancelled)
    ));
    let read = RedisAdapter
        .connect(config(endpoint, 1000), CancellationToken::new())
        .await?;
    let channel = b"owned:binary:\0\xff";
    let mut sub = exact(endpoint, channel).await?;
    assert_eq!(*sub.session.state().borrow(), RedisState::Connected);
    let _: () = redis::cmd("SELECT").arg(1).query_async(&mut peer).await?;
    for payload in [&b""[..], &[0, 255, 13, 10][..]] {
        assert_eq!(publish(&mut peer, channel, payload).await?, 1);
        let pushed = message(&mut sub).await?;
        assert_eq!(pushed.channel, channel);
        assert_eq!(pushed.pattern, None);
        assert_eq!(pushed.payload, payload);
    }
    sub.session.unsubscribe(CancellationToken::new()).await?;
    assert_eq!(*sub.session.state().borrow(), RedisState::Closed(None));
    assert_eq!(publish(&mut peer, channel, b"removed").await?, 0);
    assert_eq!(
        sub.session.unsubscribe(CancellationToken::new()).await,
        Err(RedisError::Closed)
    );
    assert_eq!(
        read.read(RedisRead::Ping, CancellationToken::new()).await?,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    checks.push("Typed admission, exact binary/empty delivery across database boundaries, explicit unsubscribe and independent read connection");

    let mut pattern = subscribe(
        endpoint,
        RedisSubscriptionBinding::Pattern(b"owned:pattern:*".to_vec()),
    )
    .await?;
    let mut channel = exact(endpoint, b"owned:pattern:one").await?;
    assert_ne!(pattern.session.id(), channel.session.id());
    assert_eq!(
        publish(&mut peer, b"owned:pattern:one", b"shared").await?,
        2
    );
    let pushed = message(&mut pattern).await?;
    assert_eq!(pushed.pattern, Some(b"owned:pattern:*".to_vec()));
    assert_eq!(pushed.channel, b"owned:pattern:one");
    assert_eq!(message(&mut channel).await?.pattern, None);
    channel
        .session
        .unsubscribe(CancellationToken::new())
        .await?;
    assert_eq!(
        publish(&mut peer, b"owned:pattern:one", b"pattern only").await?,
        1
    );
    assert_eq!(message(&mut pattern).await?.payload, b"pattern only");
    pattern
        .session
        .unsubscribe(CancellationToken::new())
        .await?;
    assert_eq!(publish(&mut peer, b"owned:pattern:one", b"none").await?, 0);
    checks.push("Separate exact/pattern connections retain distinct identity and metadata; removal never affects a neighbor");

    let mut old = exact(endpoint, b"owned:generation").await?;
    publish(&mut peer, b"owned:generation", b"old").await?;
    wait_for(|| old.messages.len() == 1).await?;
    old.session.close().await?;
    let mut new = exact(endpoint, b"owned:generation").await?;
    let queued = message(&mut old).await?;
    assert_ne!(queued.session_id, new.session.id());
    assert_eq!(queued.payload, b"old");
    publish(&mut peer, b"owned:generation", b"new").await?;
    assert_eq!(message(&mut new).await?.payload, b"new");
    new.session.close().await?;
    checks.push("Buffered old messages remain old-session data; replacement never inherits them");

    let mut full = exact(endpoint, b"owned:overflow").await?;
    for _ in 0..=MAX_REDIS_PUSHES {
        publish(&mut peer, b"owned:overflow", b"burst").await?;
    }
    assert_eq!(
        closed(full.session.state()).await?,
        RedisState::Closed(Some(RedisError::PushOverflow))
    );
    assert_eq!(full.messages.len(), MAX_REDIS_PUSHES);
    let mut count = 0;
    while full.messages.recv().await.is_some() {
        count += 1;
    }
    assert_eq!(count, MAX_REDIS_PUSHES);
    assert_eq!(
        publish(&mut peer, b"owned:overflow", b"after stop").await?,
        0
    );
    let mut large = exact(endpoint, b"owned:oversize").await?;
    publish(
        &mut peer,
        b"owned:oversize",
        &vec![42; MAX_REDIS_REPLY_BYTES],
    )
    .await?;
    assert_eq!(
        closed(large.session.state()).await?,
        RedisState::Closed(Some(RedisError::ReplyTooLarge))
    );
    assert!(large.messages.recv().await.is_none());
    assert_eq!(
        publish(&mut peer, b"owned:oversize", b"after stop").await?,
        0
    );
    checks.push("Overflow and aggregate decoded-size rejection terminate the exact owned driver without relying on callback errors");

    let drop_session = exact(endpoint, b"owned:drop-session").await?;
    let state = drop_session.session.state();
    drop(drop_session.session);
    closed(state).await?;
    let drop_inbox = exact(endpoint, b"owned:drop-inbox").await?;
    let state = drop_inbox.session.state();
    drop(drop_inbox.messages);
    closed(state).await?;
    drop_inbox.session.close().await?;
    assert_eq!(publish(&mut peer, b"owned:drop-session", b"none").await?, 0);
    assert_eq!(publish(&mut peer, b"owned:drop-inbox", b"none").await?, 0);
    checks.push("Dropping the last session owner or message receiver closes its subscription");

    let timed = RedisPubSubAdapter
        .subscribe(
            config(endpoint, 100),
            RedisSubscriptionBinding::Exact(b"owned:timeout".to_vec()),
            CancellationToken::new(),
        )
        .await?;
    pause(&mut peer).await?;
    assert_eq!(
        timed.session.unsubscribe(CancellationToken::new()).await,
        Err(RedisError::Timeout)
    );
    assert_eq!(
        closed(timed.session.state()).await?,
        RedisState::Closed(Some(RedisError::Timeout))
    );
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert_eq!(publish(&mut peer, b"owned:timeout", b"none").await?, 0);
    checks.push("Unconfirmed unsubscribe closes on deadline without restoring the subscription");

    let cancelled = exact(endpoint, b"owned:cancel").await?;
    pause(&mut peer).await?;
    let token = CancellationToken::new();
    let cancel = token.clone();
    let session = cancelled.session.clone();
    let task = tokio::spawn(async move { session.unsubscribe(token).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    cancel.cancel();
    assert_eq!(task.await?, Err(RedisError::Cancelled));
    closed(cancelled.session.state()).await?;
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert_eq!(publish(&mut peer, b"owned:cancel", b"none").await?, 0);
    let dropped = exact(endpoint, b"owned:dropped-operation").await?;
    pause(&mut peer).await?;
    let session = dropped.session.clone();
    let task = tokio::spawn(async move { session.unsubscribe(CancellationToken::new()).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    task.abort();
    let _ = task.await;
    closed(dropped.session.state()).await?;
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert_eq!(
        publish(&mut peer, b"owned:dropped-operation", b"none").await?,
        0
    );
    assert_eq!(
        read.read(RedisRead::Ping, CancellationToken::new()).await?,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    read.close().await?;
    peer_driver.close().await;
    drop(peer);
    checks.push("Cancelled and dropped admitted removal closes only the exact connection; read neighbor remains usable");

    let mut reads = Vec::new();
    for _ in 0..MAX_REDIS_SESSIONS - 1 {
        reads.push(
            RedisAdapter
                .connect(config(endpoint, 1000), CancellationToken::new())
                .await?,
        );
    }
    let limited = exact(endpoint, b"owned:capacity").await?;
    assert!(matches!(
        RedisAdapter
            .connect(config(endpoint, 1000), CancellationToken::new())
            .await,
        Err(RedisError::Busy)
    ));
    assert!(matches!(
        RedisPubSubAdapter
            .subscribe(
                config(endpoint, 1000),
                RedisSubscriptionBinding::Exact(vec![]),
                CancellationToken::new()
            )
            .await,
        Err(RedisError::Busy)
    ));
    limited.session.close().await?;
    for read in reads {
        read.close().await?;
    }
    let mut empty = exact(endpoint, b"").await?;
    let (mut peer, peer_driver) = fixture(endpoint, pid).await?;
    assert_eq!(publish(&mut peer, b"", b"empty channel").await?, 1);
    assert_eq!(message(&mut empty).await?.channel, b"");
    empty.session.close().await?;
    peer_driver.close().await;
    drop(peer);
    checks.push("Read and subscription connections share the 16-session limit; permits recover and empty channels remain valid");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (accepted, observed) = tokio::sync::oneshot::channel();
    let silent = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let (mut stream, _) = listener.accept().await?;
        let _ = accepted.send(());
        let mut bytes = Vec::new();
        tokio::time::timeout(DEADLINE, stream.read_to_end(&mut bytes)).await??;
        Ok::<_, Error>(())
    });
    let task = tokio::spawn(async move {
        RedisPubSubAdapter
            .subscribe(
                config(&format!("redis://{address}/0"), 2000),
                RedisSubscriptionBinding::Exact(b"never ready".to_vec()),
                CancellationToken::new(),
            )
            .await
    });
    observed.await?;
    task.abort();
    let _ = task.await;
    silent.await??;
    checks.push("Dropped subscribe admission closes the unresponsive handshake socket");

    let lost = exact(endpoint, b"owned:restart").await?;
    std::fs::write(root.join("stop-peer"), b"restart owned official fixture\n")?;
    wait_for(|| root.join("peer-restarted").exists()).await?;
    assert!(matches!(
        closed(lost.session.state()).await?,
        RedisState::Closed(Some(_))
    ));
    assert_eq!(
        lost.session.unsubscribe(CancellationToken::new()).await,
        Err(RedisError::Closed)
    );
    let new = exact(endpoint, b"owned:after-restart").await?;
    assert_ne!(lost.session.id(), new.session.id());
    new.session.close().await?;
    lost.session.close().await?;
    checks.push("Peer loss ends the driver; explicit fresh subscribe uses a new identity and no automatic restore");

    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "checks":checks, "scope":"Owned subscription adapter, not application or native GUI acceptance",
            "queue_capacity":MAX_REDIS_PUSHES, "retained_message_bytes":MAX_REDIS_REPLY_BYTES,
            "shared_session_capacity":MAX_REDIS_SESSIONS, "reconnect":false, "replay":false,
            "limitations":["Trusted plaintext literal-IP peers only", "PubSub crosses Redis database boundaries", "Decoded retention bounds are not hostile parser allocation limits", "Product publication and reviewed writes are separate gates"]
        }))?,
    )?;
    Ok(())
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().collect();
    let endpoint = args.get(1).ok_or("Missing endpoint")?;
    let root = PathBuf::from(args.get(2).ok_or("Missing evidence directory")?);
    let pid = args.get(3).ok_or("Missing peer PID")?.parse()?;
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?) {
        return Err("Use the approved acceptance root".into());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    if args.get(4).map(String::as_str) == Some("write-native") {
        runtime.block_on(write::native(endpoint, root, pid))?;
        drop(runtime);
        return Ok(());
    }
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(40), async {
            if args.get(4).map(String::as_str) == Some("write-application") {
                write::qualify_application(endpoint, root, pid).await
            } else if args.get(4).map(String::as_str) == Some("write") {
                write::qualify(endpoint, root, pid).await
            } else if args.get(4).map(String::as_str) == Some("publication-application") {
                publication::qualify_application(endpoint, root, pid).await
            } else if args.get(4).map(String::as_str) == Some("publication") {
                publication::qualify(endpoint, root, pid).await
            } else if args.get(4).map(String::as_str) == Some("application") {
                application::qualify(endpoint, root, pid).await
            } else {
                qualify(endpoint, root, pid).await
            }
        })
        .await?
    })?;
    drop(runtime);
    println!("Owned Redis PubSub lifecycle acceptance passed");
    Ok(())
}
