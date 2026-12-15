//! Finite unchanged-upstream PubSub qualification; product policy remains a separate gate.
use super::*;
use tokio::sync::mpsc;

struct Inbox {
    receiver: mpsc::Receiver<(u64, PushInfo)>,
    rejected: Arc<AtomicUsize>,
}

fn bounded(generation: u64) -> (AsyncConnectionConfig, Inbox) {
    let (send, receiver) = mpsc::channel(4);
    let rejected = Arc::new(AtomicUsize::new(0));
    let observed = rejected.clone();
    let config = config().set_push_sender(move |push: PushInfo| {
        if !matches!(push.kind, PushKind::Message | PushKind::PMessage) {
            return Ok(());
        }
        let bytes = push.data.iter().try_fold(0usize, |sum, value| {
            if let Value::BulkString(value) = value {
                Some(sum.saturating_add(value.len()))
            } else {
                None
            }
        });
        if bytes.is_none_or(|bytes| bytes > 65_536) || push.data.len() > 3 {
            observed.fetch_add(1, Ordering::SeqCst);
            return Err(redis::aio::SendError);
        }
        send.try_send((generation, push)).map_err(|_| {
            observed.fetch_add(1, Ordering::SeqCst);
            redis::aio::SendError
        })
    });
    (config, Inbox { receiver, rejected })
}

async fn next(inbox: &mut Inbox) -> Result<(u64, PushInfo), Error> {
    tokio::time::timeout(DEADLINE, inbox.receiver.recv())
        .await?
        .ok_or_else(|| "Push inbox closed".into())
}

async fn close(mut driver: Driver) -> Result<(), Error> {
    driver.0.abort();
    match tokio::time::timeout(DEADLINE, &mut driver.0).await? {
        Ok(()) => Ok(()),
        Err(error) if error.is_cancelled() => Ok(()),
        Err(error) => Err(error.into()),
    }
}

async fn publish(
    connection: &mut MultiplexedConnection,
    channel: &[u8],
    payload: &[u8],
) -> Result<i64, Error> {
    Ok(redis::cmd("PUBLISH")
        .arg(channel)
        .arg(payload)
        .query_async(connection)
        .await?)
}

pub(super) async fn qualify(
    endpoint: &str,
    root: &Path,
    pid: u32,
) -> Result<serde_json::Value, Error> {
    let (mut publisher, publisher_driver) = connect(endpoint, config()).await?;
    let info: String = redis::cmd("INFO")
        .arg("server")
        .query_async(&mut publisher)
        .await?;
    assert!(info
        .lines()
        .any(|line| line.trim() == format!("process_id:{pid}")));
    let resp3 = format!("{endpoint}?protocol=resp3");
    let (options, mut inbox) = bounded(1);
    let (mut subscriber, driver) = connect(&resp3, options).await?;
    let channel = b"rustman:pubsub:\0\xff";
    subscriber.subscribe(channel.as_slice()).await?;
    let _: () = redis::cmd("SELECT")
        .arg(1)
        .query_async(&mut publisher)
        .await?;
    assert_eq!(publish(&mut publisher, channel, b"").await?, 1);
    let (generation, push) = next(&mut inbox).await?;
    assert_eq!(generation, 1);
    assert_eq!(push.kind, PushKind::Message);
    assert_eq!(
        push.data,
        vec![
            Value::BulkString(channel.to_vec()),
            Value::BulkString(vec![])
        ]
    );
    assert_eq!(
        publish(&mut publisher, channel, &[0, 255, 13, 10]).await?,
        1
    );
    assert_eq!(
        next(&mut inbox).await?.1.data[1],
        Value::BulkString(vec![0, 255, 13, 10])
    );
    subscriber.unsubscribe(channel.as_slice()).await?;
    assert_eq!(publish(&mut publisher, channel, b"unsubscribed").await?, 0);
    let mut groups =
        vec!["Binary channel/payload and empty value; PubSub crosses database SELECT boundaries"];

    subscriber.subscribe("rustman:pattern:one").await?;
    subscriber.psubscribe("rustman:pattern:*").await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:pattern:one", b"two-deliveries").await?,
        2
    );
    let first = next(&mut inbox).await?.1;
    let second = next(&mut inbox).await?.1;
    let pattern = if first.kind == PushKind::PMessage {
        &first
    } else {
        &second
    };
    let exact = if first.kind == PushKind::Message {
        &first
    } else {
        &second
    };
    assert_eq!(pattern.kind, PushKind::PMessage);
    assert_eq!(exact.kind, PushKind::Message);
    assert_eq!(
        pattern.data,
        vec![
            Value::BulkString(b"rustman:pattern:*".to_vec()),
            Value::BulkString(b"rustman:pattern:one".to_vec()),
            Value::BulkString(b"two-deliveries".to_vec())
        ]
    );
    subscriber.unsubscribe("rustman:pattern:one").await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:pattern:one", b"pattern-only").await?,
        1
    );
    assert_eq!(next(&mut inbox).await?.1.kind, PushKind::PMessage);
    subscriber.punsubscribe("rustman:pattern:*").await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:pattern:one", b"none").await?,
        0
    );
    groups.push("Exact/pattern subscriptions preserve distinct metadata and explicit removal acknowledgement");

    subscriber.subscribe("rustman:generation").await?;
    publish(&mut publisher, b"rustman:generation", b"old").await?;
    wait_for(|| inbox.receiver.len() == 1).await?;
    subscriber.unsubscribe("rustman:generation").await?;
    close(driver).await?;
    let old = next(&mut inbox).await?;
    assert_eq!(old.0, 1);
    assert_eq!(old.1.data[1], Value::BulkString(b"old".to_vec()));
    let (options, mut replacement) = bounded(2);
    let (mut current, current_driver) = connect(&resp3, options).await?;
    current.subscribe("rustman:generation").await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:generation", b"new").await?,
        1
    );
    let new = next(&mut replacement).await?;
    assert_eq!(new.0, 2);
    assert_eq!(new.1.data[1], Value::BulkString(b"new".to_vec()));
    assert!(subscriber.subscribe("rustman:generation").await.is_err());
    groups.push("Queued old pushes remain old-generation data; fresh connection cannot inherit their authority");

    for _ in 0..8 {
        publish(&mut publisher, b"rustman:generation", b"burst").await?;
    }
    wait_for(|| replacement.rejected.load(Ordering::SeqCst) == 4).await?;
    assert_eq!(replacement.receiver.len(), 4);
    // A callback error is not driver shutdown; the owner must close on its failure signal.
    assert_eq!(
        redis::cmd("PING")
            .query_async::<String>(&mut current)
            .await?,
        "PONG"
    );
    close(current_driver).await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:generation", b"after-close").await?,
        0
    );
    groups.push("Bounded callback rejects overflow; callback error alone does not close upstream, explicit driver close does");

    let (options, mut oversized) = bounded(3);
    let (mut large, large_driver) = connect(&resp3, options).await?;
    large.subscribe("rustman:oversize").await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:oversize", &vec![42; 65_537]).await?,
        1
    );
    wait_for(|| oversized.rejected.load(Ordering::SeqCst) == 1).await?;
    assert!(oversized.receiver.try_recv().is_err());
    close(large_driver).await?;
    assert_eq!(
        publish(&mut publisher, b"rustman:oversize", b"after-close").await?,
        0
    );
    groups.push("Oversized decoded push is refused before retained queue admission; no decoder allocation guarantee");

    let (options, _timed_inbox) = bounded(4);
    let (mut timed, timed_driver) = connect(&resp3, options).await?;
    let _: () = redis::cmd("CLIENT")
        .arg("PAUSE")
        .arg(900)
        .arg("ALL")
        .query_async(&mut publisher)
        .await?;
    let timeout = timed.subscribe("rustman:timeout").await.unwrap_err();
    assert!(timeout.is_timeout());
    close(timed_driver).await?;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(
        publish(&mut publisher, b"rustman:timeout", b"after-timeout").await?,
        0
    );
    assert!(timed.subscribe("rustman:timeout").await.is_err());
    groups.push("Unconfirmed subscription during fixture-only server pause closes without restore or replay");

    let (options, _lost_inbox) = bounded(5);
    let (mut lost, mut lost_driver) = connect(&resp3, options).await?;
    lost.subscribe("rustman:restart").await?;
    std::fs::write(root.join("stop-peer"), b"restart owned fixture\n")?;
    wait_for(|| root.join("peer-restarted").exists()).await?;
    tokio::time::timeout(DEADLINE, &mut lost_driver.0).await??;
    assert!(lost.subscribe("rustman:restart").await.is_err());
    close(publisher_driver).await?;
    let (mut fresh, fresh_driver) = connect(endpoint, config()).await?;
    assert_eq!(
        publish(&mut fresh, b"rustman:restart", b"no-restored-subscription").await?,
        0
    );
    close(fresh_driver).await?;
    groups.push(
        "Peer loss finishes the owned driver; restart has no automatic resubscribe or publish",
    );

    Ok(
        json!({"qualified": groups, "queue_capacity":4, "overflow_rejected":replacement.rejected.load(Ordering::SeqCst),
        "separate_pubsub_connection":true, "driver_cleanup":"awaited",
        "limitations":["Upstream candidate evidence, not product or GUI acceptance", "No TLS/auth or cluster/sharded PubSub qualification", "PubSub is not database-scoped", "Publish count is not subscriber processing or durable delivery", "RESP2 unbounded PubSub API is not admitted", "Callback errors require an owned stop signal; they do not terminate the upstream driver"]}),
    )
}
