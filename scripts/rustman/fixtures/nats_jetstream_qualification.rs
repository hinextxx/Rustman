//! Finite official-peer qualification. Stream provisioning is fixture-only.
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use async_nats::{
    jetstream::{
        self,
        consumer::{pull, AckPolicy, PullConsumer},
        context::PublishErrorKind,
        message::PublishMessage,
        stream,
    },
    ConnectOptions,
};
use futures_util::StreamExt;
use serde_json::json;

type Error = Box<dyn std::error::Error + Send + Sync>;
const LIMIT: Duration = Duration::from_secs(3);
const ACK_WAIT: Duration = Duration::from_millis(350);

async fn fetch(consumer: &PullConsumer, count: usize) -> Result<Vec<jetstream::Message>, Error> {
    let mut batch = consumer
        .fetch()
        .max_messages(count)
        .max_bytes(8192)
        .expires(Duration::from_millis(200))
        .messages()
        .await?;
    let mut messages = Vec::new();
    while let Some(message) = tokio::time::timeout(LIMIT, batch.next()).await? {
        messages.push(message?);
        assert!(messages.len() <= count);
    }
    Ok(messages)
}

async fn qualify(endpoint: &str) -> Result<serde_json::Value, Error> {
    let attempted = Arc::new(AtomicBool::new(false));
    let client = ConnectOptions::new()
        .name("Rustman finite JetStream qualification")
        .connection_timeout(LIMIT)
        .client_capacity(32)
        .subscription_capacity(32)
        .reconnect_to_server_callback(move |_, _| {
            let first = !attempted.swap(true, Ordering::SeqCst);
            async move {
                if first {
                    None
                } else {
                    std::future::pending().await
                }
            }
        })
        .connect(endpoint)
        .await?;
    let js = jetstream::context::ContextBuilder::new()
        .timeout(ACK_WAIT)
        .ack_timeout(ACK_WAIT)
        .max_ack_inflight(1)
        .backpressure_on_inflight(false)
        .concurrency_limit(Some(1))
        .build(client.clone());

    // A broker administrator provisions these objects, never a product action.
    let mut stream = js
        .create_stream(stream::Config {
            name: "RUSTMAN_FINITE".into(),
            subjects: vec!["rustman.js.data".into()],
            storage: stream::StorageType::Memory,
            max_bytes: 65_536,
            max_messages: 16,
            max_message_size: 4096,
            max_consumers: 1,
            duplicate_window: Duration::from_secs(10),
            ..Default::default()
        })
        .await?;
    stream
        .create_consumer(pull::Config {
            durable_name: Some("reader".into()),
            ack_policy: AckPolicy::Explicit,
            ack_wait: ACK_WAIT,
            max_ack_pending: 4,
            max_deliver: 4,
            max_batch: 4,
            max_bytes: 8192,
            max_expires: Duration::from_secs(2),
            ..Default::default()
        })
        .await?;
    let mut consumer: PullConsumer = js
        .get_consumer_from_stream("reader", "RUSTMAN_FINITE")
        .await?;
    assert_eq!(
        consumer.info().await?.config.ack_policy,
        AckPolicy::Explicit
    );

    let payload = vec![0, 255, 65, 13, 10];
    let outbound = || {
        PublishMessage::build()
            .payload(payload.clone().into())
            .header("X-Rustman", "finite")
            .message_id("finite-explicit-id")
            .expected_stream("RUSTMAN_FINITE")
    };
    let ack = js
        .send_publish("rustman.js.data", outbound())
        .await?
        .await?;
    assert_eq!(ack.stream, "RUSTMAN_FINITE");
    assert_eq!(ack.sequence, 1);
    assert!(!ack.duplicate);
    let duplicate = js
        .send_publish("rustman.js.data", outbound())
        .await?
        .await?;
    assert!(duplicate.duplicate);
    assert_eq!(duplicate.sequence, ack.sequence);
    assert_eq!(stream.info().await?.state.messages, 1);

    let first = fetch(&consumer, 1)
        .await?
        .pop()
        .ok_or("Missing first delivery")?;
    assert_eq!(first.payload.as_ref(), payload);
    assert_eq!(
        first
            .headers
            .as_ref()
            .and_then(|h| h.get("X-Rustman"))
            .map(|h| h.as_str()),
        Some("finite")
    );
    let info = first.info()?;
    assert_eq!(info.stream, "RUSTMAN_FINITE");
    assert_eq!(info.consumer, "reader");
    assert_eq!(info.stream_sequence, 1);
    assert_eq!(info.delivered, 1);
    // Dropping a displayed delivery is not an ACK.
    drop(first);
    assert_eq!(consumer.info().await?.num_ack_pending, 1);
    tokio::time::sleep(ACK_WAIT + Duration::from_millis(100)).await;
    let redelivered = fetch(&consumer, 1)
        .await?
        .pop()
        .ok_or("Missing redelivery")?;
    let info = redelivered.info()?;
    assert_eq!(info.stream_sequence, 1);
    assert!(info.delivered >= 2);
    let deliveries = info.delivered;
    redelivered.double_ack().await?;
    assert_eq!(consumer.info().await?.num_ack_pending, 0);
    assert!(fetch(&consumer, 2).await?.is_empty());

    assert!(js.get_stream("MISSING").await.is_err());
    assert!(js
        .get_consumer_from_stream::<pull::Config, _, _>("missing", "RUSTMAN_FINITE")
        .await
        .is_err());
    assert_eq!(stream.info().await?.state.consumer_count, 1);
    let no_stream = js
        .publish("rustman.js.missing", "data".into())
        .await?
        .await
        .unwrap_err();
    assert_eq!(no_stream.kind(), PublishErrorKind::StreamNotFound);
    assert!(js
        .publish("rustman.js.data", vec![0; 20_000].into())
        .await
        .is_err());

    // A fixture relay stores a real message but withholds its publisher's ACK.
    // This models an ambiguous outcome without editing the server or library.
    let mut relay = client.subscribe("rustman.js.relay").await?;
    client.flush().await?;
    let uncertain = js
        .publish("rustman.js.relay", "stored-without-reply".into())
        .await?;
    let denied = js
        .publish("rustman.js.relay", "must-not-send".into())
        .await
        .unwrap_err();
    assert_eq!(denied.kind(), PublishErrorKind::MaxAckPending);
    let forwarded = tokio::time::timeout(LIMIT, relay.next())
        .await?
        .ok_or("Missing relay message")?;
    let relay_js = jetstream::context::ContextBuilder::new()
        .timeout(ACK_WAIT)
        .max_ack_inflight(1)
        .build(client.clone());
    let persisted = relay_js
        .publish("rustman.js.data", forwarded.payload)
        .await?
        .await?;
    assert_eq!(persisted.sequence, 2);
    let timeout = uncertain.await.unwrap_err();
    assert_eq!(timeout.kind(), PublishErrorKind::TimedOut);
    assert!(tokio::time::timeout(ACK_WAIT, relay.next()).await.is_err());
    assert_eq!(stream.info().await?.state.messages, 2);
    let stored = fetch(&consumer, 1)
        .await?
        .pop()
        .ok_or("Missing ambiguous publish")?;
    assert_eq!(stored.payload.as_ref(), b"stored-without-reply");
    stored.double_ack().await?;

    // Cancel an admitted publish's wait; neither cancellation nor timeout is rollback.
    let cancelled = js
        .publish("rustman.js.relay", "cancelled-wait".into())
        .await?;
    let arrived = tokio::time::timeout(LIMIT, relay.next())
        .await?
        .ok_or("Missing cancelled publish")?;
    assert_eq!(arrived.payload.as_ref(), b"cancelled-wait");
    assert!(
        tokio::time::timeout(Duration::from_millis(25), async { cancelled.await })
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(ACK_WAIT + Duration::from_millis(100), relay.next())
            .await
            .is_err()
    );

    // Bounded blocking pull cancellation releases local interest, not server work.
    let mut pending = consumer
        .batch()
        .max_messages(1)
        .max_bytes(8192)
        .expires(Duration::from_millis(250))
        .messages()
        .await?;
    assert!(
        tokio::time::timeout(Duration::from_millis(25), pending.next())
            .await
            .is_err()
    );
    drop(pending);
    tokio::time::sleep(Duration::from_millis(350)).await;
    let state = consumer.info().await?;
    assert_eq!(state.num_waiting, 0);
    assert_eq!(state.num_ack_pending, 0);
    assert_eq!(stream.info().await?.state.messages, 2);
    relay.unsubscribe().await?;
    client.flush().await?;

    // Minimal reproducer for upstream Batch's byte-budget terminal handling.
    for _ in 0..3 {
        js.publish("rustman.js.data", vec![7; 3500].into())
            .await?
            .await?;
    }
    let mut bounded = consumer
        .fetch()
        .max_messages(4)
        .max_bytes(8192)
        .expires(Duration::from_millis(200))
        .messages()
        .await?;
    let mut byte_budget_count = 0;
    let mut byte_budget_terminal = None;
    while let Some(item) = tokio::time::timeout(LIMIT, bounded.next()).await? {
        match item {
            Ok(message) => {
                byte_budget_count += 1;
                message.double_ack().await?;
            }
            Err(error) => {
                byte_budget_terminal = Some(error.to_string());
                break;
            }
        }
    }
    assert_eq!(byte_budget_count, 2);

    Ok(json!({
        "qualified": ["publish_ack_and_explicit_duplicate_id", "binary_payload_and_headers",
            "existing_consumer_bounded_fetch", "redelivery_metadata_without_auto_ack",
            "explicit_confirmed_ack", "empty_fetch_and_missing_objects", "payload_and_inflight_limits",
            "stored_publish_withheld_ack_is_ambiguous_no_replay", "cancelled_publish_wait_no_replay",
            "cancelled_pull_expires_without_ack"],
        "redelivery_count": deliveries,
        "stream_messages_at_exit": 5,
        "byte_budget_reproducer": {"received_before_terminal": byte_budget_count, "terminal_error": byte_budget_terminal},
        "limits": {"pull_messages": 4, "pull_bytes": 8192, "publish_ack_inflight": 1},
        "limitations": ["No product or GUI qualification", "Fixture alone provisions stream and consumer",
            "Byte-budget multi-message fetch is not product-qualified; inspect the retained reproducer terminal",
            "Cancellation cannot recall admitted broker work; blocking pulls expire remotely",
            "Acknowledgement is not subscriber processing, durable disk or exactly-once proof",
            "No automatic reconnect, republish or ACK"]
    }))
}

fn main() -> Result<(), Error> {
    let endpoint = std::env::args().nth(1).ok_or("Endpoint required")?;
    let root = PathBuf::from(std::env::args().nth(2).ok_or("Evidence path required")?);
    rustls::crypto::CryptoProvider::install_default(rustls_graviola::default_provider())
        .map_err(|_| "Crypto provider already installed")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mode = std::env::args().nth(3);
    if matches!(
        mode.as_deref(),
        Some("provision-owned" | "provision-native")
    ) {
        runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(10),
                provision_owned(&endpoint, mode.as_deref() == Some("provision-native")),
            )
            .await?
        })?;
        drop(runtime);
        return Ok(());
    }
    let result = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(20), qualify(&endpoint)).await
    });
    drop(runtime);
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&result??)?,
    )?;
    Ok(())
}

async fn provision_owned(endpoint: &str, native: bool) -> Result<(), Error> {
    let client = ConnectOptions::new()
        .connection_timeout(LIMIT)
        .connect(endpoint)
        .await?;
    let js = jetstream::ContextBuilder::new()
        .timeout(LIMIT)
        .build(client);
    let stream = js
        .create_stream(stream::Config {
            name: "RUSTMAN_OWNED".into(),
            subjects: vec!["rustman.owned.js.data".into()],
            storage: stream::StorageType::Memory,
            max_bytes: 262_144,
            max_messages: 64,
            max_message_size: 16384,
            max_consumers: 4,
            duplicate_window: Duration::from_secs(if native { 120 } else { 10 }),
            ..Default::default()
        })
        .await?;
    for (name, policy, backoff) in [
        ("reader", AckPolicy::Explicit, vec![]),
        ("noack", AckPolicy::None, vec![]),
        ("backoff", AckPolicy::Explicit, vec![Duration::from_secs(2)]),
        ("fast", AckPolicy::Explicit, vec![]),
    ] {
        stream
            .create_consumer(pull::Config {
                durable_name: Some(name.into()),
                ack_policy: policy,
                backoff,
                ack_wait: Duration::from_secs(if native && name == "reader" { 120 } else { 2 }),
                max_ack_pending: if policy == AckPolicy::None { 0 } else { 8 },
                max_deliver: if policy == AckPolicy::None { 0 } else { 4 },
                max_batch: 4,
                max_bytes: 65536,
                max_expires: Duration::from_secs(2),
                ..Default::default()
            })
            .await?;
    }
    Ok(())
}
