//! Finite PUBLISH evidence against an official peer, including withheld real replies.
use super::*;
use rustman_application::protocol::redis::publication::*;
use rustman_network::redis::RedisPublishAdapter;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
#[path = "redis_publish_application.rs"]
mod application;

pub(super) async fn qualify_application(
    endpoint: &str,
    root: PathBuf,
    pid: u32,
) -> Result<(), Error> {
    application::qualify(endpoint, root, pid).await
}

pub(super) struct Relay {
    pub(super) endpoint: String,
    pub(super) withheld: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<Result<(), Error>>>,
}

impl Relay {
    async fn new(endpoint: &str, publication: &RedisPublication) -> Result<Self, Error> {
        // Match bytes produced by the public upstream command encoder, not an owned RESP codec.
        let expected = redis::cmd("PUBLISH")
            .arg(&publication.channel)
            .arg(&publication.payload)
            .get_packed_command();
        Self::command(endpoint, expected).await
    }

    pub(super) async fn command(endpoint: &str, expected: Vec<u8>) -> Result<Self, Error> {
        Self::with_deadline(endpoint, expected, DEADLINE).await
    }

    pub(super) async fn with_deadline(endpoint: &str, expected: Vec<u8>, deadline: Duration) -> Result<Self, Error> {
        let address = config(endpoint, 1000).address()?;
        if expected.is_empty() || expected.len() > 4096 {
            return Err("Relay requires a bounded nonempty upstream-encoded command".into());
        }
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let local = listener.local_addr()?;
        let withheld = Arc::new(AtomicBool::new(false));
        let dropping = withheld.clone();
        let task = tokio::spawn(async move {
            tokio::time::timeout(deadline, async move {
                let (client, _) = listener.accept().await?;
                let peer = TcpStream::connect(address).await?;
                let (mut input, mut output) = client.into_split();
                let (mut upstream, mut forward) = peer.into_split();
                let requested = dropping.clone();
                let sending = async move {
                    let mut history = Vec::new();
                    let mut bytes = [0; 1024];
                    loop {
                        let count = input.read(&mut bytes).await?;
                        if count == 0 {
                            return Ok::<_, Error>(());
                        }
                        if history.len() + count > 8192 {
                            return Err("Fixture relay input exceeded its finite limit".into());
                        }
                        history.extend_from_slice(&bytes[..count]);
                        if history
                            .windows(expected.len())
                            .any(|bytes| bytes == expected)
                        {
                            requested.store(true, Ordering::Release);
                        }
                        forward.write_all(&bytes[..count]).await?;
                    }
                };
                let receiving = async move {
                    let mut bytes = [0; 1024];
                    loop {
                        let count = upstream.read(&mut bytes).await?;
                        if count == 0 {
                            return Ok::<_, Error>(());
                        }
                        if !dropping.load(Ordering::Acquire) {
                            output.write_all(&bytes[..count]).await?;
                        }
                    }
                };
                tokio::select! { result=sending=>result, result=receiving=>result }
            })
            .await?
        });
        Ok(Self {
            endpoint: format!("redis://{local}/0"),
            withheld,
            task: Some(task),
        })
    }

    pub(super) fn finished(&self) -> bool {
        self.task.as_ref().is_none_or(|task| task.is_finished())
    }

    pub(super) async fn abort(mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    pub(super) async fn close(mut self) -> Result<(), Error> {
        if let Some(mut task) = self.task.take() {
            match tokio::time::timeout(DEADLINE, &mut task).await {
                Ok(result) => result??,
                Err(error) => {
                    task.abort();
                    let _ = task.await;
                    return Err(error.into());
                }
            }
        }
        Ok(())
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

fn publication(channel: &[u8], payload: &[u8]) -> RedisPublication {
    RedisPublication {
        channel: channel.to_vec(),
        payload: payload.to_vec(),
    }
}

async fn send(
    endpoint: &str,
    channel: &[u8],
    payload: &[u8],
) -> Result<RedisPublishOutcome, Error> {
    Ok(RedisPublishAdapter
        .publish(
            config(endpoint, 1000),
            publication(channel, payload),
            CancellationToken::new(),
        )
        .await?)
}

fn record(checks: &mut Vec<&'static str>, label: &'static str) {
    println!("Passed: {label}");
    checks.push(label);
}

pub(super) async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut peer, peer_driver) = fixture(endpoint, pid).await?;
    let mut checks = Vec::new();
    assert!(publication(&vec![0; MAX_REDIS_KEY + 1], b"")
        .validate()
        .is_err());
    assert!(publication(b"one", &vec![0; MAX_REDIS_REPLY_BYTES])
        .validate()
        .is_err());
    let token = CancellationToken::new();
    token.cancel();
    assert_eq!(
        RedisPublishAdapter
            .publish(
                config(endpoint, 1000),
                publication(b"cancelled", b"none"),
                token
            )
            .await,
        Err(RedisError::Cancelled)
    );
    assert_eq!(
        send(endpoint, b"", b"").await?,
        RedisPublishOutcome::Confirmed { receivers: 0 }
    );
    let mut exact = exact(endpoint, b"publish:binary:\0\xff").await?;
    let mut pattern = subscribe(
        endpoint,
        RedisSubscriptionBinding::Pattern(b"publish:*".to_vec()),
    )
    .await?;
    for payload in [&b""[..], &[0, 255, 13, 10][..]] {
        assert_eq!(
            send(endpoint, b"publish:binary:\0\xff", payload).await?,
            RedisPublishOutcome::Confirmed { receivers: 2 }
        );
        assert_eq!(message(&mut exact).await?.payload, payload);
        let received = message(&mut pattern).await?;
        assert_eq!(received.payload, payload);
        assert_eq!(received.pattern, Some(b"publish:*".to_vec()));
    }
    exact.session.close().await?;
    pattern.session.close().await?;
    record(&mut checks,"Typed admission, cancelled-before-send, zero receivers, binary/empty payload and two acknowledged receiving subscriptions");

    // Restrict only the verified disposable fixture, then restore it before later groups.
    let _: () = redis::cmd("ACL")
        .arg("SETUSER")
        .arg("default")
        .arg("-publish")
        .query_async(&mut peer)
        .await?;
    let rejected = send(endpoint, b"denied", b"not sent").await;
    let _: () = redis::cmd("ACL")
        .arg("SETUSER")
        .arg("default")
        .arg("+publish")
        .query_async(&mut peer)
        .await?;
    assert_eq!(rejected?, RedisPublishOutcome::Rejected);
    record(&mut checks,"Explicit broker rejection is distinct from missing confirmation; no raw diagnostics escape the typed port");

    let mut subscriber = super::exact(endpoint, b"publish:uncertain").await?;
    for action in ["timeout", "cancel", "drop"] {
        let command = publication(b"publish:uncertain", action.as_bytes());
        let relay = Relay::new(endpoint, &command).await?;
        let scope = relay.endpoint.clone();
        let token = CancellationToken::new();
        let cancel = token.clone();
        let task = tokio::spawn(async move {
            RedisPublishAdapter
                .publish(
                    config(&scope, if action == "timeout" { 200 } else { 2000 }),
                    command,
                    token,
                )
                .await
        });
        assert_eq!(message(&mut subscriber).await?.payload, action.as_bytes());
        assert!(relay.withheld.load(Ordering::Acquire));
        match action {
            "timeout" => assert_eq!(
                task.await??,
                RedisPublishOutcome::Unconfirmed(RedisPublishUnconfirmed::Timeout)
            ),
            "cancel" => {
                cancel.cancel();
                assert_eq!(
                    task.await??,
                    RedisPublishOutcome::Unconfirmed(RedisPublishUnconfirmed::Cancelled)
                );
            }
            _ => {
                task.abort();
                assert!(matches!(task.await,Err(error) if error.is_cancelled()));
            }
        }
        relay.close().await?;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            subscriber.messages.try_recv().is_err(),
            "Unconfirmed publication was unexpectedly repeated"
        );
    }
    subscriber.session.close().await?;
    record(&mut checks,"Actual subscriber delivery with withheld reply yields timeout/cancel uncertainty; dropped publication closes its relay socket without replay");

    peer_driver.close().await;
    drop(peer);
    let mut capacity = Vec::new();
    for _ in 0..MAX_REDIS_SESSIONS {
        capacity.push(
            RedisAdapter
                .connect(config(endpoint, 1000), CancellationToken::new())
                .await?,
        );
    }
    assert_eq!(
        RedisPublishAdapter
            .publish(
                config(endpoint, 1000),
                publication(b"capacity", b"none"),
                CancellationToken::new()
            )
            .await,
        Err(RedisError::Busy)
    );
    for client in capacity {
        client.close().await?;
    }
    assert_eq!(
        send(endpoint, b"capacity", b"released").await?,
        RedisPublishOutcome::Confirmed { receivers: 0 }
    );
    record(&mut checks,"One-shot publishers share existing read/subscription capacity and release their permits on completion");

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (accepted, observed) = tokio::sync::oneshot::channel();
    let silent = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let _ = accepted.send(());
        let mut bytes = Vec::new();
        tokio::time::timeout(DEADLINE, stream.read_to_end(&mut bytes)).await??;
        Ok::<_, Error>(())
    });
    let task = tokio::spawn(async move {
        RedisPublishAdapter
            .publish(
                config(&format!("redis://{address}/0"), 2000),
                publication(b"never", b"admitted"),
                CancellationToken::new(),
            )
            .await
    });
    observed.await?;
    task.abort();
    let _ = task.await;
    silent.await??;
    record(
        &mut checks,
        "Dropped publication handshake closes its exact socket before command admission",
    );

    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "checks":checks, "scope":"Owned one-shot PUBLISH adapter against an official peer and finite reply-withholding relay",
            "replay":false, "cleanup":"acknowledged",
            "limitations":["Receiver count is neither processing nor durable delivery", "Plaintext trusted IP peer only", "PubSub crosses database boundaries", "No key writes, application/native publication authoring or cluster support"]
        }))?,
    )?;
    Ok(())
}
