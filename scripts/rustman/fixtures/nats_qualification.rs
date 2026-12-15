//! Finite real-server qualification, not a product adapter or unit test.
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use async_nats::{Client, ConnectOptions, Event, HeaderMap, Message, Subscriber};
use futures_util::StreamExt;
use serde_json::json;

type Error = Box<dyn std::error::Error + Send + Sync>;
const DEADLINE: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Events {
    connected: AtomicUsize,
    disconnected: AtomicUsize,
    slow: AtomicUsize,
    closed: AtomicUsize,
    blocked_reconnect: AtomicUsize,
    dropped_reconnect: AtomicUsize,
}

struct ReconnectGuard(Arc<Events>);
impl Drop for ReconnectGuard {
    fn drop(&mut self) {
        self.0.dropped_reconnect.fetch_add(1, Ordering::SeqCst);
    }
}

fn options(events: &Arc<Events>, capacity: usize) -> ConnectOptions {
    let observed = events.clone();
    let reconnect = events.clone();
    let attempts = Arc::new(AtomicUsize::new(0));
    ConnectOptions::new()
        .name("Rustman finite qualification")
        .connection_timeout(DEADLINE)
        .request_timeout(Some(Duration::from_millis(250)))
        .client_capacity(32)
        .subscription_capacity(capacity)
        // Zero means unlimited, not disabled. Suspend reconnection through the
        // public selection API; an exclusively owned runtime cancels this future.
        .reconnect_to_server_callback(move |_, _| {
            let reconnect = reconnect.clone();
            let first = attempts.fetch_add(1, Ordering::SeqCst) == 0;
            async move {
                if first {
                    None
                } else {
                    reconnect.blocked_reconnect.fetch_add(1, Ordering::SeqCst);
                    let _guard = ReconnectGuard(reconnect);
                    std::future::pending().await
                }
            }
        })
        .event_callback(move |event| {
            let observed = observed.clone();
            async move {
                let counter = match event {
                    Event::Connected => &observed.connected,
                    Event::Disconnected => &observed.disconnected,
                    Event::SlowConsumer(_) => &observed.slow,
                    Event::Closed => &observed.closed,
                    _ => return,
                };
                counter.fetch_add(1, Ordering::SeqCst);
            }
        })
}

async fn receive(sub: &mut Subscriber) -> Result<Message, Error> {
    tokio::time::timeout(DEADLINE, sub.next())
        .await?
        .ok_or_else(|| "Subscription closed unexpectedly".into())
}

async fn wait_for(mut condition: impl FnMut() -> bool) -> Result<(), Error> {
    tokio::time::timeout(DEADLINE, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}

async fn drain(client: &Client, events: &Events) -> Result<(), Error> {
    client.drain().await?;
    wait_for(|| events.closed.load(Ordering::SeqCst) > 0).await
}

async fn qualify(
    endpoint: &str,
    root: &Path,
    events: &Arc<Events>,
) -> Result<serde_json::Value, Error> {
    let client = options(events, 64).connect(endpoint).await?;
    let mut sub = client.subscribe("rustman.core.*").await?;
    let mut replies = client.subscribe("rustman.reply").await?;
    client.flush().await?;
    let mut headers = HeaderMap::new();
    headers.insert("X-Rustman", "finite");
    let bytes = vec![0, 255, 65, 13, 10];
    client
        .publish_with_reply_and_headers(
            "rustman.core.binary",
            "rustman.reply",
            headers,
            bytes.clone().into(),
        )
        .await?;
    client.flush().await?;
    let received = receive(&mut sub).await?;
    assert_eq!(received.subject.as_str(), "rustman.core.binary");
    assert_eq!(received.payload.as_ref(), bytes);
    assert_eq!(
        received.reply.as_ref().map(|s| s.as_str()),
        Some("rustman.reply")
    );
    assert_eq!(
        received
            .headers
            .as_ref()
            .and_then(|h| h.get("X-Rustman"))
            .map(|s| s.as_str()),
        Some("finite")
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(120), replies.next())
            .await
            .is_err()
    );
    client
        .publish(received.reply.unwrap(), "explicit reply".into())
        .await?;
    assert_eq!(
        receive(&mut replies).await?.payload.as_ref(),
        b"explicit reply"
    );

    let mut q1 = client
        .queue_subscribe("rustman.queue", "workers".into())
        .await?;
    let mut q2 = client
        .queue_subscribe("rustman.queue", "workers".into())
        .await?;
    client.flush().await?;
    for value in 0..16_u8 {
        client.publish("rustman.queue", vec![value].into()).await?;
    }
    client.flush().await?;
    let mut values = Vec::new();
    tokio::time::timeout(DEADLINE, async {
        for _ in 0..16 {
            let message = tokio::select! { m = q1.next() => m, m = q2.next() => m }.unwrap();
            values.push(message.payload[0]);
        }
    })
    .await?;
    values.sort();
    assert_eq!(values, (0..16_u8).collect::<Vec<_>>());
    assert!(tokio::time::timeout(Duration::from_millis(120), async {
        tokio::select! { m = q1.next() => m, m = q2.next() => m }
    })
    .await
    .is_err());

    let mut responder = client.subscribe("rustman.request").await?;
    client.flush().await?;
    let response_client = client.clone();
    let reply = tokio::spawn(async move {
        let request = receive(&mut responder).await?;
        response_client
            .publish(
                request.reply.ok_or("Missing request inbox")?,
                request.payload,
            )
            .await?;
        Ok::<_, Error>(())
    });
    assert_eq!(
        client
            .request("rustman.request", "roundtrip".into())
            .await?
            .payload
            .as_ref(),
        b"roundtrip"
    );
    reply.await??;
    assert_eq!(
        client
            .request("rustman.absent", "x".into())
            .await
            .unwrap_err()
            .kind(),
        async_nats::RequestErrorKind::NoResponders
    );
    let _silent = client.subscribe("rustman.silent").await?;
    client.flush().await?;
    assert_eq!(
        client
            .request("rustman.silent", "x".into())
            .await
            .unwrap_err()
            .kind(),
        async_nats::RequestErrorKind::TimedOut
    );
    for subject in ["", "invalid subject", "invalid\r\nPING"] {
        assert!(
            client
                .publish(subject.to_string(), "x".into())
                .await
                .is_err(),
            "Invalid publish admitted: {subject:?}"
        );
    }
    assert!(client.subscribe("invalid subject").await.is_err());
    assert!(client
        .queue_subscribe("valid", "invalid group".into())
        .await
        .is_err());
    assert!(client
        .publish("rustman.large", vec![0; 20_000].into())
        .await
        .is_err());
    sub.unsubscribe().await?;
    client.flush().await?;
    client
        .publish("rustman.core.binary", "after unsubscribe".into())
        .await?;
    assert!(tokio::time::timeout(DEADLINE, sub.next()).await?.is_none());

    let slow_events = Arc::new(Events::default());
    let slow = options(&slow_events, 4).connect(endpoint).await?;
    let mut slow_sub = slow.subscribe("rustman.slow").await?;
    slow.flush().await?;
    for _ in 0..256 {
        client.publish("rustman.slow", vec![7; 1024].into()).await?;
    }
    client.flush().await?;
    slow.flush().await?;
    wait_for(|| slow_events.slow.load(Ordering::SeqCst) > 0).await?;
    let mut retained = 0;
    while matches!(
        tokio::time::timeout(Duration::from_millis(100), slow_sub.next()).await,
        Ok(Some(_))
    ) {
        retained += 1;
        assert!(retained <= 4);
    }
    assert_eq!(retained, 4);
    drain(&slow, &slow_events).await?;
    assert!(slow.publish("rustman.slow", "closed".into()).await.is_err());

    std::fs::write(root.join("stop-peer"), b"ready\n")?;
    wait_for(|| events.disconnected.load(Ordering::SeqCst) > 0).await?;
    wait_for(|| root.join("peer-restarted").exists()).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(events.connected.load(Ordering::SeqCst), 1);
    assert_eq!(events.blocked_reconnect.load(Ordering::SeqCst), 1);
    assert_eq!(
        client.connection_state(),
        async_nats::connection::State::Disconnected
    );
    Ok(json!({
        "core": "passed",
        "binary_headers_reply": "exact receipt; no automatic reply",
        "queue_group": "16 unique deliveries across two consumers",
        "request_reply": "passed",
        "no_responders": "distinct NoResponders error",
        "timeout": "distinct TimedOut error",
        "invalid_framing_subjects": 3,
        "invalid_subscription_and_queue": "rejected",
        "over_server_payload_limit": "rejected",
        "unsubscribe": "closed; later publish not received",
        "slow_consumer": {"capacity": 4, "retained": retained, "reported": slow_events.slow.load(Ordering::SeqCst)},
        "explicit_drain": "Closed observed; subsequent publish rejected",
        "loss_restart": "Disconnected; no automatic reconnect or replay",
        "limitations": ["No product GUI or persistence qualification", "Core publish is not durable delivery", "TLS and JetStream require separate evidence", "Upstream publish validation permits wildcards and empty tokens; application admission must reject them before enqueue"]
    }))
}

fn main() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let endpoint = args.get(1).ok_or("Missing fixture endpoint")?;
    let root = PathBuf::from(args.get(2).ok_or("Missing evidence directory")?);
    if !endpoint.starts_with("nats://127.0.0.1:")
        || !root
            .canonicalize()?
            .starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?)
    {
        return Err("Use only the authorized loopback fixture and volume".into());
    }
    rustls_graviola::default_provider()
        .install_default()
        .map_err(|_| "TLS provider already installed")?;
    let events = Arc::new(Events::default());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(40), qualify(endpoint, &root, &events)).await?
    });
    drop(runtime);
    let mut report = result?;
    assert_eq!(
        events.dropped_reconnect.load(Ordering::SeqCst),
        1,
        "Owned runtime must release the suspended reconnect task"
    );
    report["owned_runtime_shutdown"] =
        json!("Suspended reconnect future dropped; no background task retained");
    std::fs::write(root.join("wire.json"), serde_json::to_vec_pretty(&report)?)?;
    println!("NATS core wire and owned-runtime lifecycle qualification passed");
    Ok(())
}
