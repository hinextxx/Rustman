//! Finite owned-adapter exercise against the authorized official loopback peer.
use std::{path::PathBuf, time::Duration};

use rustman_application::protocol::nats::*;
use rustman_network::nats::NatsAdapter;
use tokio_util::sync::CancellationToken;

type Error = Box<dyn std::error::Error + Send + Sync>;

async fn connect(endpoint: &str, timeout_ms: u32) -> Result<NatsConnection, NatsError> {
    NatsAdapter
        .connect(
            NatsConfig {
                endpoint: endpoint.into(),
                timeout_ms,
                security: None,
            },
            CancellationToken::new(),
        )
        .await
}
async fn execute(
    connection: &NatsConnection,
    command: NatsCommand,
) -> Result<NatsOutcome, NatsError> {
    connection
        .session
        .execute(command, CancellationToken::new())
        .await
}
fn subscribe(id: &str, subject: &str, queue: Option<&str>) -> NatsCommand {
    NatsCommand::Subscribe {
        id: id.into(),
        subject: subject.into(),
        queue_group: queue.map(str::to_owned),
    }
}
fn publish(subject: &str, payload: Vec<u8>) -> NatsCommand {
    NatsCommand::Publish {
        subject: subject.into(),
        reply: None,
        headers: vec![],
        payload,
    }
}
fn request(subject: &str) -> NatsCommand {
    NatsCommand::Request {
        subject: subject.into(),
        headers: vec![],
        payload: b"request".to_vec(),
    }
}
async fn receive(connection: &mut NatsConnection) -> Result<NatsMessage, Error> {
    Ok(
        tokio::time::timeout(Duration::from_secs(3), connection.messages.recv())
            .await?
            .ok_or("Message stream closed")?,
    )
}
async fn closed(connection: &NatsConnection) -> Result<NatsState, Error> {
    let mut state = connection.session.state();
    let value = tokio::time::timeout(
        Duration::from_secs(5),
        state.wait_for(|s| matches!(s, NatsState::Closed(_))),
    )
    .await??
    .clone();
    Ok(value)
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let endpoint = std::env::args().nth(1).ok_or("Missing fixture endpoint")?;
    let root = PathBuf::from(
        std::env::args()
            .nth(2)
            .ok_or("Missing acceptance directory")?,
    );
    let address: std::net::SocketAddr = endpoint
        .strip_prefix("nats://")
        .ok_or("Expected NATS endpoint")?
        .parse()?;
    if address.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?)
    {
        return Err("Only the authorized loopback fixture and volume are allowed".into());
    }
    let mut checks = Vec::new();
    for invalid in [
        "tls://127.0.0.1:4222",
        "nats://user:secret@127.0.0.1:4222",
        "nats://localhost:4222",
        "nats://127.0.0.1:0",
        "nats://127.0.0.1:4222?auth=secret",
    ] {
        assert!(matches!(
            connect(invalid, 2_000).await,
            Err(NatsError::Invalid(_))
        ));
    }
    let publisher = connect(&endpoint, 2_000).await?;
    let mut subscriber = connect(&endpoint, 2_000).await?;
    assert_eq!(*publisher.session.state().borrow(), NatsState::Connected);
    let NatsOutcome::Subscribed(binary) =
        execute(&subscriber, subscribe("binary", "rustman.owned.*", None)).await?
    else {
        return Err("Expected subscription handle".into());
    };
    for subject in ["rustman.*", "rustman..bad", "rustman.>", "a\rb"] {
        assert!(matches!(
            execute(&publisher, publish(subject, vec![])).await,
            Err(NatsError::Invalid(_))
        ));
    }
    assert!(matches!(
        execute(&publisher, publish("rustman.owned.limit", vec![0; 16_384])).await,
        Err(NatsError::Invalid(_))
    ));
    assert_eq!(*publisher.session.state().borrow(), NatsState::Connected);
    checks.push(
        "Invalid subjects and advertised payload limit rejected without closing a healthy session",
    );

    execute(
        &publisher,
        NatsCommand::Publish {
            subject: "rustman.owned.binary".into(),
            reply: Some("rustman.reply".into()),
            headers: vec![
                ("X-Trace".into(), "first".into()),
                ("X-Trace".into(), "second".into()),
            ],
            payload: vec![0, 255, 13, 10],
        },
    )
    .await?;
    let message = receive(&mut subscriber).await?;
    assert_eq!(message.subscription, Some(binary.clone()));
    assert_eq!(message.payload, [0, 255, 13, 10]);
    assert_eq!(message.reply.as_deref(), Some("rustman.reply"));
    assert_eq!(
        message.headers,
        [
            ("X-Trace".into(), "first".into()),
            ("X-Trace".into(), "second".into())
        ]
    );
    execute(
        &subscriber,
        NatsCommand::Unsubscribe {
            subscription: binary.clone(),
        },
    )
    .await?;
    execute(&publisher, publish("rustman.owned.binary", vec![9])).await?;
    assert!(
        tokio::time::timeout(Duration::from_millis(150), subscriber.messages.recv())
            .await
            .is_err()
    );
    checks.push("Exact binary metadata and duplicate headers; explicit unsubscribe stops subsequent delivery");
    let NatsOutcome::Subscribed(replacement) =
        execute(&subscriber, subscribe("binary", "rustman.owned.*", None)).await?
    else {
        return Err("Expected replacement handle".into());
    };
    assert_ne!(binary.generation, replacement.generation);
    assert!(matches!(
        execute(
            &subscriber,
            NatsCommand::Unsubscribe {
                subscription: binary
            }
        )
        .await,
        Err(NatsError::Invalid(_))
    ));
    execute(&publisher, publish("rustman.owned.new", vec![7])).await?;
    assert_eq!(
        receive(&mut subscriber).await?.subscription,
        Some(replacement.clone())
    );
    execute(
        &subscriber,
        NatsCommand::Unsubscribe {
            subscription: replacement,
        },
    )
    .await?;
    checks
        .push("A stale unsubscribe cannot remove a replacement subscription with the same row ID");

    let mut q1 = connect(&endpoint, 2_000).await?;
    let mut q2 = connect(&endpoint, 2_000).await?;
    let NatsOutcome::Subscribed(first) =
        execute(&q1, subscribe("queue", "rustman.queue", Some("workers"))).await?
    else {
        return Err("Missing queue handle".into());
    };
    let NatsOutcome::Subscribed(second) =
        execute(&q2, subscribe("queue", "rustman.queue", Some("workers"))).await?
    else {
        return Err("Missing queue handle".into());
    };
    assert_eq!(first.generation, second.generation);
    assert_ne!(first.session_id, second.session_id);
    assert!(matches!(
        execute(
            &q2,
            NatsCommand::Unsubscribe {
                subscription: first
            }
        )
        .await,
        Err(NatsError::Invalid(_))
    ));
    for value in 0..16 {
        execute(&publisher, publish("rustman.queue", vec![value])).await?;
    }
    let mut values = Vec::new();
    for _ in 0..16 {
        let message = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::select! { m = q1.messages.recv() => m, m = q2.messages.recv() => m }
        })
        .await?
        .ok_or("Queue stream closed")?;
        values.push(message.payload[0]);
    }
    values.sort();
    assert_eq!(values, (0..16).collect::<Vec<_>>());
    q1.session.close().await?;
    q2.session.close().await?;
    checks.push(
        "A subscription handle from another session cannot remove the same row ID and generation",
    );
    checks.push(
        "Queue group distributes sixteen messages exactly once across two independent sessions",
    );

    let mut responder = connect(&endpoint, 2_000).await?;
    execute(&responder, subscribe("reply", "rustman.request", None)).await?;
    let session = publisher.session.clone();
    let pending = tokio::spawn(async move {
        session
            .execute(request("rustman.request"), CancellationToken::new())
            .await
    });
    let incoming = receive(&mut responder).await?;
    execute(
        &responder,
        publish(
            incoming.reply.as_deref().ok_or("Missing reply target")?,
            incoming.payload.clone(),
        ),
    )
    .await?;
    assert!(matches!(pending.await??, NatsOutcome::Reply(m) if m.payload == incoming.payload));
    assert_eq!(
        execute(&publisher, request("rustman.absent")).await,
        Err(NatsError::NoResponders)
    );
    assert_eq!(*publisher.session.state().borrow(), NatsState::Connected);
    checks.push("Explicit request/reply and distinct no-responders outcome without implicit response publishing");

    let timed = connect(&endpoint, 150).await?;
    assert_eq!(
        execute(&timed, request("rustman.request")).await,
        Err(NatsError::Timeout)
    );
    assert_eq!(
        closed(&timed).await?,
        NatsState::Closed(Some(NatsError::Timeout))
    );
    receive(&mut responder).await?;
    let cancelled = connect(&endpoint, 2_000).await?;
    let session = cancelled.session.clone();
    let cancellation = CancellationToken::new();
    let trigger = cancellation.clone();
    let pending = tokio::spawn(async move {
        session
            .execute(request("rustman.request"), cancellation)
            .await
    });
    receive(&mut responder).await?;
    trigger.cancel();
    assert_eq!(pending.await?, Err(NatsError::Cancelled));
    closed(&cancelled).await?;
    checks.push("Timeout and cancellation terminate their owned runtime rather than replaying uncertain work");

    let occupied = connect(&endpoint, 2_000).await?;
    let session = occupied.session.clone();
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let active =
        tokio::spawn(async move { session.execute(request("rustman.request"), cancel).await });
    receive(&mut responder).await?;
    let mut queued = Box::pin(
        occupied
            .session
            .execute(publish("rustman.queued", vec![2]), CancellationToken::new()),
    );
    assert!(futures_util::poll!(&mut queued).is_pending());
    assert_eq!(
        execute(&occupied, publish("rustman.queued", vec![3])).await,
        Err(NatsError::Busy)
    );
    trigger.cancel();
    assert_eq!(active.await?, Err(NatsError::Cancelled));
    assert_eq!(queued.await, Err(NatsError::Closed));
    closed(&occupied).await?;
    checks.push("One in-flight operation and one queued command bound admission; cancellation discards queued work");

    let limited = connect(&endpoint, 2_000).await?;
    let mut handles = Vec::new();
    for number in 0..MAX_NATS_SUBSCRIPTIONS {
        let NatsOutcome::Subscribed(handle) = execute(
            &limited,
            subscribe(&format!("limit-{number}"), "rustman.capacity", None),
        )
        .await?
        else {
            return Err("Missing subscription handle".into());
        };
        handles.push(handle);
    }
    assert!(matches!(
        execute(&limited, subscribe("overflow", "rustman.capacity", None)).await,
        Err(NatsError::Invalid(_))
    ));
    for subscription in handles {
        execute(&limited, NatsCommand::Unsubscribe { subscription }).await?;
    }
    limited.session.close().await?;
    checks
        .push("Eight subscriptions admitted, ninth rejected, all exact handles explicitly removed");

    let slow = connect(&endpoint, 2_000).await?;
    execute(&slow, subscribe("slow", "rustman.slow", None)).await?;
    for _ in 0..64 {
        execute(&publisher, publish("rustman.slow", vec![1])).await?;
    }
    assert_eq!(
        closed(&slow).await?,
        NatsState::Closed(Some(NatsError::SlowConsumer))
    );
    assert!(slow.messages.len() <= MAX_NATS_MESSAGES);
    checks.push("Receive retention remains bounded and slow consumers close with visible state");

    subscriber.session.close().await?;
    responder.session.close().await?;
    let orphan = connect(&endpoint, 2_000).await?;
    let mut orphan_state = orphan.session.state();
    drop(orphan);
    tokio::time::timeout(
        Duration::from_secs(5),
        orphan_state.wait_for(|s| matches!(s, NatsState::Closed(_))),
    )
    .await??;
    checks.push("Dropping the last owner acknowledges runtime destruction");

    std::fs::write(root.join("stop-peer"), "restart\n")?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !root.join("peer-restarted").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    closed(&publisher).await?;
    assert_eq!(
        execute(&publisher, publish("rustman.no.replay", vec![42])).await,
        Err(NatsError::Closed)
    );
    let mut fresh = connect(&endpoint, 2_000).await?;
    execute(&fresh, subscribe("fresh", "rustman.no.replay", None)).await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(fresh.messages.try_recv().is_err());
    fresh.session.close().await?;
    checks.push(
        "Restart leaves the old session closed; an explicit new connection has no replayed message",
    );

    let mut capacity = Vec::new();
    for _ in 0..MAX_NATS_SESSIONS {
        capacity.push(connect(&endpoint, 2_000).await?);
    }
    assert!(matches!(
        connect(&endpoint, 2_000).await,
        Err(NatsError::Busy)
    ));
    for connection in capacity {
        connection.session.close().await?;
    }
    connect(&endpoint, 2_000).await?.session.close().await?;
    checks.push("Global session cap rejects overflow and cleanup releases every capacity permit");
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "status": "passed", "checks": checks, "scope": "Owned Core adapter, not GUI/TLS/auth/JetStream or hostile decoder qualification"
        }))?,
    )?;
    println!(
        "Owned NATS adapter acceptance passed ({} workflows)",
        checks.len()
    );
    Ok(())
}
