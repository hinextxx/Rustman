//! Finite one-key SET acceptance against the verified disposable official peer.
use super::*;
use rustman_application::protocol::redis::write::*;
use rustman_network::redis::RedisWriteAdapter;
use std::sync::atomic::Ordering;
#[path = "redis_write_application.rs"]
mod application;
#[path = "redis_write_native.rs"]
mod native;
pub(super) use native::run as native;

pub(super) async fn qualify_application(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    application::qualify(endpoint, root, pid).await
}

fn command(key: &[u8], value: &[u8]) -> RedisSet {
    RedisSet {
        key: key.to_vec(),
        value: value.to_vec(),
        condition: RedisSetCondition::Always,
        expiry: RedisSetExpiry::Keep,
    }
}

async fn set(endpoint: &str, command: RedisSet) -> Result<RedisWriteOutcome, Error> {
    Ok(RedisWriteAdapter
        .set(config(endpoint, 2000), command, CancellationToken::new())
        .await?)
}

async fn get(peer: &mut MultiplexedConnection, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    Ok(redis::cmd("GET").arg(key).query_async(peer).await?)
}

async fn ttl(peer: &mut MultiplexedConnection, key: &[u8]) -> Result<i64, Error> {
    Ok(redis::cmd("PTTL").arg(key).query_async(peer).await?)
}

fn record(checks: &mut Vec<&'static str>, label: &'static str) {
    println!("Passed: {label}");
    checks.push(label);
}

pub(super) async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut peer, driver) = fixture(endpoint, pid).await?;
    let mut checks = Vec::new();
    assert!(
        command(&vec![0; MAX_REDIS_KEY + 1], b"")
            .validate()
            .is_err()
    );
    assert!(
        command(b"key", &vec![0; MAX_REDIS_REPLY_BYTES])
            .validate()
            .is_err()
    );
    let mut invalid = command(b"invalid", b"not applied");
    invalid.expiry = RedisSetExpiry::AfterMillis(0);
    assert!(invalid.validate().is_err());
    let token = CancellationToken::new();
    token.cancel();
    assert_eq!(
        RedisWriteAdapter
            .set(
                config(endpoint, 2000),
                command(b"cancelled", b"none"),
                token
            )
            .await,
        Err(RedisError::Cancelled)
    );
    assert_eq!(get(&mut peer, b"cancelled").await?, None);
    for (key, value) in [
        (b"".as_slice(), b"".as_slice()),
        (b"binary:\0\xff".as_slice(), &[0, 255, 10, 13]),
    ] {
        assert_eq!(
            set(endpoint, command(key, value)).await?,
            RedisWriteOutcome::Applied
        );
        assert_eq!(get(&mut peer, key).await?, Some(value.to_vec()));
    }
    let value = vec![42; MAX_REDIS_REPLY_BYTES - b"budget".len()];
    assert_eq!(
        set(endpoint, command(b"budget", &value)).await?,
        RedisWriteOutcome::Applied
    );
    assert_eq!(get(&mut peer, b"budget").await?, Some(value));
    record(
        &mut checks,
        "Validated size/expiry and pre-admission cancellation; exact empty/binary and maximum combined key/value bytes",
    );

    let mut conditional = command(b"conditional", b"first");
    conditional.condition = RedisSetCondition::IfPresent;
    assert_eq!(
        set(endpoint, conditional.clone()).await?,
        RedisWriteOutcome::ConditionNotMet
    );
    conditional.condition = RedisSetCondition::IfAbsent;
    assert_eq!(
        set(endpoint, conditional.clone()).await?,
        RedisWriteOutcome::Applied
    );
    conditional.value = b"second".to_vec();
    assert_eq!(
        set(endpoint, conditional.clone()).await?,
        RedisWriteOutcome::ConditionNotMet
    );
    assert_eq!(
        get(&mut peer, b"conditional").await?,
        Some(b"first".to_vec())
    );
    conditional.condition = RedisSetCondition::IfPresent;
    assert_eq!(
        set(endpoint, conditional).await?,
        RedisWriteOutcome::Applied
    );
    assert_eq!(
        get(&mut peer, b"conditional").await?,
        Some(b"second".to_vec())
    );
    let _: i64 = redis::cmd("LPUSH")
        .arg("list-key")
        .arg("list value")
        .query_async(&mut peer)
        .await?;
    let mut replacement = command(b"list-key", b"now string");
    replacement.condition = RedisSetCondition::IfPresent;
    assert_eq!(
        set(endpoint, replacement).await?,
        RedisWriteOutcome::Applied
    );
    assert_eq!(
        get(&mut peer, b"list-key").await?,
        Some(b"now string".to_vec())
    );
    let database_one = format!(
        "{}/1",
        endpoint
            .strip_suffix("/0")
            .ok_or("Expected fixture db zero")?
    );
    assert_eq!(
        set(&database_one, command(b"database-only", b"one")).await?,
        RedisWriteOutcome::Applied
    );
    assert_eq!(get(&mut peer, b"database-only").await?, None);
    let _: () = redis::cmd("SELECT").arg(1).query_async(&mut peer).await?;
    assert_eq!(
        get(&mut peer, b"database-only").await?,
        Some(b"one".to_vec())
    );
    let _: () = redis::cmd("SELECT").arg(0).query_async(&mut peer).await?;
    record(
        &mut checks,
        "NX/XX return explicit conditional no-op; SET can replace another type; selected database is honored",
    );

    let mut expiry = command(b"expiry", b"first");
    expiry.expiry = RedisSetExpiry::AfterMillis(5000);
    assert_eq!(
        set(endpoint, expiry.clone()).await?,
        RedisWriteOutcome::Applied
    );
    let before = ttl(&mut peer, b"expiry").await?;
    assert!((1..=5000).contains(&before));
    tokio::time::sleep(Duration::from_millis(25)).await;
    expiry.expiry = RedisSetExpiry::Keep;
    assert_eq!(
        set(endpoint, expiry.clone()).await?,
        RedisWriteOutcome::Applied
    );
    let kept = ttl(&mut peer, b"expiry").await?;
    assert!(kept > 0 && kept < before);
    expiry.expiry = RedisSetExpiry::Persistent;
    assert_eq!(
        set(endpoint, expiry.clone()).await?,
        RedisWriteOutcome::Applied
    );
    assert_eq!(ttl(&mut peer, b"expiry").await?, -1);
    expiry.expiry = RedisSetExpiry::AfterMillis(150);
    assert_eq!(set(endpoint, expiry).await?, RedisWriteOutcome::Applied);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(get(&mut peer, b"expiry").await?, None);
    assert_eq!(
        set(endpoint, command(b"new-kept", b"persistent")).await?,
        RedisWriteOutcome::Applied
    );
    assert_eq!(ttl(&mut peer, b"new-kept").await?, -1);
    record(
        &mut checks,
        "Explicit keep/remove/replace TTL semantics and new-key KEEPTTL persistence verified by real readback",
    );

    let _: () = redis::cmd("ACL")
        .arg("SETUSER")
        .arg("default")
        .arg("-set")
        .query_async(&mut peer)
        .await?;
    let rejected = set(endpoint, command(b"denied", b"not applied")).await;
    let _: () = redis::cmd("ACL")
        .arg("SETUSER")
        .arg("default")
        .arg("+set")
        .query_async(&mut peer)
        .await?;
    assert_eq!(rejected?, RedisWriteOutcome::Rejected);
    assert_eq!(get(&mut peer, b"denied").await?, None);
    record(
        &mut checks,
        "Official peer rejection stays distinct from conditional no-op and lost acknowledgement",
    );

    for action in ["timeout", "cancel", "drop"] {
        let key = format!("uncertain:{action}").into_bytes();
        let value = format!("applied:{action}").into_bytes();
        let mutation = command(&key, &value);
        let encoded = redis::cmd("SET")
            .arg(&key)
            .arg(&value)
            .arg("KEEPTTL")
            .get_packed_command();
        let relay = publication::Relay::command(endpoint, encoded).await?;
        let scope = relay.endpoint.clone();
        let token = CancellationToken::new();
        let cancel = token.clone();
        let task = tokio::spawn(async move {
            RedisWriteAdapter
                .set(
                    config(&scope, if action == "timeout" { 200 } else { 2000 }),
                    mutation,
                    token,
                )
                .await
        });
        tokio::time::timeout(DEADLINE, async {
            while get(&mut peer, &key).await? != Some(value.clone()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, Error>(())
        })
        .await??;
        assert!(relay.withheld.load(Ordering::Acquire));
        match action {
            "timeout" => assert_eq!(
                task.await??,
                RedisWriteOutcome::Unconfirmed(RedisWriteUnconfirmed::Timeout)
            ),
            "cancel" => {
                cancel.cancel();
                assert_eq!(
                    task.await??,
                    RedisWriteOutcome::Unconfirmed(RedisWriteUnconfirmed::Cancelled)
                );
            }
            _ => {
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
            }
        }
        relay.close().await?;
        let _: () = redis::cmd("SET")
            .arg(&key)
            .arg("later fixture value")
            .query_async(&mut peer)
            .await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(
            get(&mut peer, &key).await?,
            Some(b"later fixture value".to_vec())
        );
    }
    record(
        &mut checks,
        "Actual applied SET with withheld reply yields timeout/cancel uncertainty; dropped future closes and later fixture value is not overwritten by replay",
    );
    driver.close().await;
    drop(peer);
    let mut sessions = Vec::new();
    for _ in 0..MAX_REDIS_SESSIONS {
        sessions.push(
            RedisAdapter
                .connect(config(endpoint, 1000), CancellationToken::new())
                .await?,
        );
    }
    assert_eq!(
        RedisWriteAdapter
            .set(
                config(endpoint, 1000),
                command(b"capacity", b"not admitted"),
                CancellationToken::new()
            )
            .await,
        Err(RedisError::Busy)
    );
    for session in sessions {
        session.close().await?;
    }
    assert_eq!(
        set(endpoint, command(b"capacity", b"recovered")).await?,
        RedisWriteOutcome::Applied
    );
    record(
        &mut checks,
        "SET shares the existing sixteen-session limit and releases capacity on every terminal path",
    );
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "scope":"Typed one-key SET adapter against an official peer; not application review or native GUI qualification",
            "checks":checks, "replay":false, "limitations":["Trusted literal-IP plaintext only", "No durability guarantee", "No arbitrary commands or key deletion", "Application review and GUI remain separate gates"]
        }))?,
    )?;
    Ok(())
}
