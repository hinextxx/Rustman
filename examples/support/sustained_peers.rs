//! Application NATS and Redis subscriptions against pinned out-of-process peers.
use super::{Fixture, Samples, DEADLINE};
use anyhow::{bail, ensure, Context, Result};
use redis::{aio::MultiplexedConnection, cmd, Client};
use rustman_application::{
    nats::{NatsService, NatsTranscript},
    protocol::{
        nats::*,
        redis::{pubsub::*, RedisConfig, RedisError, RedisState},
    },
    redis::RedisPubSubService,
};
use serde_json::{json, Value};
use std::fs;
use tokio::time::{timeout, Instant};
use tokio_util::sync::CancellationToken;

const CHANNEL: &str = "sustained.loopback";

pub(super) async fn nats_load(
    fixture: &Fixture,
    service: &NatsService,
    epoch: usize,
    end: Instant,
) -> Result<Value> {
    let (client, mut inbox) = service
        .connect(
            NatsConfig {
                endpoint: fixture.nats_endpoint.clone(),
                timeout_ms: 3000,
                security: None,
            },
            CancellationToken::new(),
        )
        .await?;
    let NatsOutcome::Subscribed(handle) = client
        .execute(
            NatsCommand::Subscribe {
                id: "history".into(),
                subject: CHANNEL.into(),
                queue_group: None,
            },
            CancellationToken::new(),
        )
        .await?
    else {
        bail!("NATS subscription missing")
    };
    let mut retained = NatsTranscript::default();
    let mut latency = Samples::default();
    let mut timer = fixture.timer();
    while timer.tick().await < end {
        let payload = format!("nats/{epoch}/{}", latency.0.len()).into_bytes();
        let start = Instant::now();
        ensure!(
            client
                .execute(
                    NatsCommand::Publish {
                        subject: CHANNEL.into(),
                        reply: None,
                        headers: vec![],
                        payload: payload.clone()
                    },
                    CancellationToken::new()
                )
                .await?
                == NatsOutcome::Published
        );
        let message = timeout(DEADLINE, inbox.recv())
            .await?
            .context("NATS inbox closed")?;
        ensure!(
            message.payload == payload
                && message.subject == CHANNEL
                && message.subscription.as_ref() == Some(&handle)
                && client.accepts(&message),
            "Unexpected NATS delivery"
        );
        latency.record(start);
        retained.push(message)?;
    }
    let count = latency.0.len();
    ensure!(
        retained.messages().len() == count.min(MAX_NATS_MESSAGES)
            && retained.evicted() as usize == count.saturating_sub(MAX_NATS_MESSAGES)
    );
    // Wait for the coordinator to stop this peer, then reject the old lease.
    fs::write(fixture.root.join(format!("nats-stop-{epoch}")), b"")?;
    timeout(
        DEADLINE,
        client
            .state()
            .wait_for(|s| matches!(s, NatsState::Closed(_))),
    )
    .await??;
    ensure!(!client.accepts(
        retained
            .messages()
            .back()
            .context("NATS transcript empty")?
    ));
    ensure!(inbox.recv().await.is_none());
    client.close().await?;
    Ok(json!({
        "round_trip": latency.report()?,
        "session": handle.session_id,
        "retained": retained.messages().len(),
        "evicted": retained.evicted(),
    }))
}

async fn publish(sender: &mut MultiplexedConnection, payload: &[u8]) -> Result<()> {
    let count: i64 = cmd("PUBLISH")
        .arg(CHANNEL)
        .arg(payload)
        .query_async(sender)
        .await?;
    ensure!(count == 1, "Unexpected count of Redis subscribers");
    Ok(())
}

pub(super) async fn redis_load(
    fixture: &Fixture,
    service: &RedisPubSubService,
    epoch: usize,
    end: Instant,
) -> Result<Value> {
    let publisher = Client::open(fixture.redis_endpoint.clone())?;
    let mut sender = publisher.get_multiplexed_async_connection().await?;
    let expected_pid = fs::read_to_string(fixture.root.join(format!("redis-pid-{epoch}")))?;
    let info: String = cmd("INFO").arg("server").query_async(&mut sender).await?;
    ensure!(
        info.lines()
            .any(|line| line == format!("process_id:{expected_pid}")),
        "Wrong Redis fixture"
    );
    let config = RedisConfig {
        security: None,
        endpoint: fixture.redis_endpoint.clone(),
        timeout_ms: 3000,
    };
    let binding = RedisSubscriptionBinding::Exact(CHANNEL.as_bytes().to_vec());
    if epoch == 0 {
        // Never drain this consumer. Admission past the bound must close the old
        // lease and discard the buffered messages before the next subscription.
        let (slow, mut inbox) = service
            .subscribe(config.clone(), binding.clone(), CancellationToken::new())
            .await?;
        for _ in 0..=MAX_REDIS_PUSHES {
            publish(&mut sender, b"burst").await?;
        }
        let mut state = slow.state();
        timeout(
            DEADLINE,
            state.wait_for(|s| matches!(s, RedisState::Closed(_))),
        )
        .await??;
        ensure!(matches!(
            *state.borrow(),
            RedisState::Closed(Some(RedisError::PushOverflow))
        ));
        ensure!(inbox.recv().await.is_none());
        slow.close().await?;
    }
    let (client, mut inbox) = service
        .subscribe(config, binding, CancellationToken::new())
        .await?;
    let mut latency = Samples::default();
    let mut timer = fixture.timer();
    let mut last = None;
    while timer.tick().await < end {
        let payload = format!("redis/{epoch}/{}", latency.0.len()).into_bytes();
        let start = Instant::now();
        publish(&mut sender, &payload).await?;
        let message = timeout(DEADLINE, inbox.recv())
            .await?
            .context("Redis inbox closed")?;
        ensure!(
            message.payload == payload
                && message.channel == CHANNEL.as_bytes()
                && client.accepts(&message),
            "Unexpected Redis delivery"
        );
        latency.record(start);
        last = Some(message);
    }
    drop(sender);
    fs::write(fixture.root.join(format!("redis-stop-{epoch}")), b"")?;
    timeout(
        DEADLINE,
        client
            .state()
            .wait_for(|s| matches!(s, RedisState::Closed(Some(_)))),
    )
    .await??;
    ensure!(
        !client.accepts(&last.context("Redis did not receive messages")?)
            && inbox.recv().await.is_none()
    );
    client.close().await?;
    Ok(json!({
        "round_trip": latency.report()?,
        "session": client.id(),
    }))
}
