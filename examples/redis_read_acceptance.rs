//! Finite owned read-port acceptance against the authorized official Redis fixture.
use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

use redis::{aio::MultiplexedConnection, AsyncConnectionConfig};
use rustman_application::protocol::redis::*;
use rustman_network::redis::RedisAdapter;
use serde_json::json;
use tokio_util::sync::CancellationToken;

type Error = Box<dyn std::error::Error + Send + Sync>;

struct FixtureDriver(Option<tokio::task::JoinHandle<()>>);
impl FixtureDriver {
    async fn close(mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
            let _ = task.await;
        }
    }
}
impl Drop for FixtureDriver {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

async fn seed(endpoint: &str, pid: u32) -> Result<(MultiplexedConnection, FixtureDriver), Error> {
    let config = RedisConfig {
        security: None,
        endpoint: endpoint.into(),
        timeout_ms: 2000,
    };
    let stream = tokio::net::TcpStream::connect(config.address()?).await?;
    let client = redis::Client::open(endpoint)?;
    let (mut connection, driver) = MultiplexedConnection::new_with_config(
        client.get_connection_info().redis_settings(),
        stream,
        AsyncConnectionConfig::new()
            .set_pipeline_buffer_size(1)
            .set_concurrency_limit(1)
            .set_response_timeout(Some(Duration::from_secs(2))),
    )
    .await?;
    let driver = FixtureDriver(Some(tokio::spawn(driver)));
    let info: String = redis::cmd("INFO")
        .arg("server")
        .query_async(&mut connection)
        .await?;
    assert!(
        info.lines()
            .any(|line| line.trim() == format!("process_id:{pid}")),
        "Wrong peer owner"
    );
    for (key, value) in [
        (b"read:binary:\0\xff".to_vec(), vec![0, 255, 65, 10]),
        (b"read:empty".to_vec(), Vec::new()),
        (b"read:large".to_vec(), vec![42; MAX_REDIS_REPLY_BYTES + 1]),
        (Vec::new(), b"empty key".to_vec()),
        (b"read:long-ttl".to_vec(), b"ttl".to_vec()),
    ] {
        let _: () = redis::cmd("SET")
            .arg(key)
            .arg(value)
            .query_async(&mut connection)
            .await?;
    }
    let _: i64 = redis::cmd("PEXPIREAT")
        .arg("read:long-ttl")
        .arg(i64::MAX)
        .query_async(&mut connection)
        .await?;
    let _: i64 = redis::cmd("HSET")
        .arg("read:hash")
        .arg("field")
        .arg("value")
        .query_async(&mut connection)
        .await?;
    for index in 0..40 {
        let _: () = redis::cmd("SET")
            .arg(format!("read:scan:{index}"))
            .arg("fixture")
            .query_async(&mut connection)
            .await?;
    }
    Ok((connection, driver))
}

async fn connect(endpoint: &str, timeout_ms: u32) -> Result<Arc<dyn RedisSession>, Error> {
    Ok(RedisAdapter
        .connect(
            RedisConfig {
                security: None,
                endpoint: endpoint.into(),
                timeout_ms,
            },
            CancellationToken::new(),
        )
        .await?)
}

async fn read(client: &Arc<dyn RedisSession>, command: RedisRead) -> Result<RedisReply, Error> {
    Ok(client.read(command, CancellationToken::new()).await?)
}

async fn closed(mut state: tokio::sync::watch::Receiver<RedisState>) -> Result<(), Error> {
    tokio::time::timeout(
        Duration::from_secs(3),
        state.wait_for(|s| matches!(s, RedisState::Closed(_))),
    )
    .await??;
    Ok(())
}

async fn pause(fixture: &mut MultiplexedConnection) -> Result<(), Error> {
    let _: () = redis::cmd("CLIENT")
        .arg("PAUSE")
        .arg(500)
        .arg("ALL")
        .query_async(fixture)
        .await?;
    Ok(())
}

async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut fixture, fixture_driver) = seed(endpoint, pid).await?;
    let mut checks = Vec::new();
    for endpoint in [
        "rediss://127.0.0.1:6379/0",
        "redis://localhost:6379/0",
        "redis://user:secret@127.0.0.1:6379/0",
        "redis://127.0.0.1:6379/16",
        "redis://127.0.0.1:6379/0?protocol=resp3",
    ] {
        assert!(RedisConfig {
            security: None,
            endpoint: endpoint.into(),
            timeout_ms: 1000
        }
        .address()
        .is_err());
    }
    assert!(RedisRead::Get {
        key: vec![0; MAX_REDIS_KEY + 1]
    }
    .validate()
    .is_err());
    assert!(RedisRead::Scan {
        cursor: 0,
        pattern: vec![],
        count: 129
    }
    .validate()
    .is_err());
    checks.push("endpoint and typed read admission");

    let client = connect(endpoint, 1000).await?;
    assert_eq!(
        read(&client, RedisRead::Ping).await?,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    for (key, value) in [
        (
            b"read:binary:\0\xff".to_vec(),
            RedisValue::Bytes(vec![0, 255, 65, 10]),
        ),
        (b"read:empty".to_vec(), RedisValue::Bytes(vec![])),
        (b"read:missing".to_vec(), RedisValue::Nil),
        (vec![], RedisValue::Bytes(b"empty key".to_vec())),
    ] {
        assert_eq!(
            read(&client, RedisRead::Get { key }).await?,
            RedisReply::Value(value)
        );
    }
    assert_eq!(
        read(
            &client,
            RedisRead::Strlen {
                key: b"read:binary:\0\xff".to_vec()
            }
        )
        .await?,
        RedisReply::Value(RedisValue::Integer(4))
    );
    assert_eq!(
        read(
            &client,
            RedisRead::Type {
                key: b"read:hash".to_vec()
            }
        )
        .await?,
        RedisReply::Value(RedisValue::Simple("hash".into()))
    );
    assert!(
        matches!(read(&client, RedisRead::Get {key:b"read:hash".to_vec()}).await?, RedisReply::ServerError {code, ..} if code == "WRONGTYPE")
    );
    assert_eq!(*client.state().borrow(), RedisState::Connected);
    assert_eq!(
        read(
            &client,
            RedisRead::Ttl {
                key: b"read:missing".to_vec()
            }
        )
        .await?,
        RedisReply::Value(RedisValue::Integer(-2))
    );
    assert_eq!(
        read(
            &client,
            RedisRead::Ttl {
                key: b"read:empty".to_vec()
            }
        )
        .await?,
        RedisReply::Value(RedisValue::Integer(-1))
    );
    assert!(
        matches!(read(&client, RedisRead::Ttl {key:b"read:long-ttl".to_vec()}).await?, RedisReply::Value(RedisValue::Integer(value)) if value > 1_i64 << 53)
    );
    checks.push(
        "exact binary, empty versus missing, empty key, large integer, type and server error",
    );

    let mut cursor = 0;
    let mut seen = BTreeSet::new();
    let mut pages = 0;
    loop {
        let RedisReply::ScanPage { cursor: next, keys } = read(
            &client,
            RedisRead::Scan {
                cursor,
                pattern: b"read:scan:*".to_vec(),
                count: 3,
            },
        )
        .await?
        else {
            return Err("Not a scan page".into());
        };
        pages += 1;
        assert!(pages < 128);
        seen.extend(keys);
        cursor = next;
        if cursor == 0 {
            break;
        }
    }
    assert_eq!(seen.len(), 40);
    checks.push("explicit cursor pages reach completion without hidden enumeration");

    let oversized = connect(endpoint, 1000).await?;
    assert_eq!(
        oversized
            .read(
                RedisRead::Get {
                    key: b"read:large".to_vec()
                },
                CancellationToken::new()
            )
            .await,
        Err(RedisError::ReplyTooLarge)
    );
    oversized.close().await?;
    assert!(matches!(*oversized.state().borrow(), RedisState::Closed(_)));
    assert_eq!(
        read(&client, RedisRead::Ping).await?,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    checks.push("oversized retained reply terminates only its exact connection");

    let timed = connect(endpoint, 100).await?;
    pause(&mut fixture).await?;
    assert_eq!(
        timed.read(RedisRead::Ping, CancellationToken::new()).await,
        Err(RedisError::Timeout)
    );
    timed.close().await?;
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert_eq!(
        timed.read(RedisRead::Ping, CancellationToken::new()).await,
        Err(RedisError::Closed)
    );
    checks.push("timeout closes the driver with no implicit reconnect");

    let cancelled = connect(endpoint, 1000).await?;
    pause(&mut fixture).await?;
    let token = CancellationToken::new();
    let cancel = token.clone();
    let active = cancelled.clone();
    let task = tokio::spawn(async move { active.read(RedisRead::Ping, token).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    let waiting = cancelled.clone();
    let queued = tokio::spawn(async move {
        waiting
            .read(RedisRead::Ping, CancellationToken::new())
            .await
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        cancelled
            .read(RedisRead::Ping, CancellationToken::new())
            .await,
        Err(RedisError::Busy)
    );
    cancel.cancel();
    assert_eq!(task.await?, Err(RedisError::Cancelled));
    assert_eq!(queued.await?, Err(RedisError::Closed));
    closed(cancelled.state()).await?;
    tokio::time::sleep(Duration::from_millis(550)).await;
    checks.push("queue admission is bounded; cancellation closes and discards queued reads");

    let dropped = connect(endpoint, 1000).await?;
    pause(&mut fixture).await?;
    let state = dropped.state();
    let task = tokio::spawn(async move {
        dropped
            .read(RedisRead::Ping, CancellationToken::new())
            .await
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    task.abort();
    let _ = task.await;
    closed(state).await?;
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert_eq!(
        read(&client, RedisRead::Ping).await?,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    checks.push("dropped admitted future closes its connection without affecting a neighbor");

    let dropped = connect(endpoint, 1000).await?;
    let state = dropped.state();
    drop(dropped);
    closed(state).await?;
    client.close().await?;
    fixture_driver.close().await;
    drop(fixture);
    let mut capacity = Vec::new();
    for _ in 0..MAX_REDIS_SESSIONS {
        capacity.push(connect(endpoint, 1000).await?);
    }
    assert!(matches!(
        RedisAdapter
            .connect(
                RedisConfig {
                    security: None,
                    endpoint: endpoint.into(),
                    timeout_ms: 1000
                },
                CancellationToken::new()
            )
            .await,
        Err(RedisError::Busy)
    ));
    for session in capacity {
        session.close().await?;
    }
    connect(endpoint, 1000).await?.close().await?;
    checks.push("last-owner drop, bounded session admission and permit recovery");

    // A silent accepted TCP peer exercises cancellation during the upstream handshake.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (accepted, wait_accepted) = tokio::sync::oneshot::channel();
    let silent = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let (mut stream, _) = listener.accept().await?;
        let _ = accepted.send(());
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut bytes)).await??;
        Ok::<_, Error>(())
    });
    let task = tokio::spawn(async move {
        RedisAdapter
            .connect(
                RedisConfig {
                    security: None,
                    endpoint: format!("redis://{address}/0"),
                    timeout_ms: 2000,
                },
                CancellationToken::new(),
            )
            .await
    });
    wait_accepted.await?;
    task.abort();
    let _ = task.await;
    silent.await??;
    checks.push("dropped connect future closes silent handshake socket");
    let before_restart = connect(endpoint, 1000).await?;
    std::fs::write(root.join("stop-peer"), b"ready\n")?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("peer-restarted").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    closed(before_restart.state()).await?;
    assert_eq!(
        before_restart
            .read(RedisRead::Ping, CancellationToken::new())
            .await,
        Err(RedisError::Closed)
    );
    let replacement = connect(endpoint, 1000).await?;
    assert_eq!(
        read(&replacement, RedisRead::Ping).await?,
        RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    replacement.close().await?;
    checks.push("peer loss terminates old owner; restart requires explicit connect");
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(
            &json!({"checks":checks,"scan_pages":pages,"scope":"owned read-only adapter; no GUI, authentication or TLS claim"}),
        )?,
    )?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        return Err("Expected endpoint, isolated evidence directory and peer PID".into());
    }
    tokio::time::timeout(
        Duration::from_secs(30),
        qualify(&args[1], PathBuf::from(&args[2]), args[3].parse()?),
    )
    .await??;
    println!("Redis read adapter acceptance passed");
    Ok(())
}
