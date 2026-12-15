//! Finite official Redis peer qualification, not a product command console.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use redis::{aio::MultiplexedConnection, AsyncConnectionConfig, PushInfo, PushKind, Value};
use serde_json::json;

type Error = Box<dyn std::error::Error + Send + Sync>;
const DEADLINE: Duration = Duration::from_secs(4);
mod redis_pubsub_qualification;

struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn config() -> AsyncConnectionConfig {
    AsyncConnectionConfig::new()
        .set_pipeline_buffer_size(4)
        .set_concurrency_limit(1)
        .set_response_timeout(Some(Duration::from_millis(300)))
}

async fn connect(
    endpoint: &str,
    config: AsyncConnectionConfig,
) -> Result<(MultiplexedConnection, Driver), Error> {
    let client = redis::Client::open(endpoint)?;
    let address = endpoint
        .strip_prefix("redis://")
        .ok_or("Expected isolated Redis endpoint")?
        .split('/')
        .next()
        .ok_or("Missing address")?;
    let stream = tokio::time::timeout(DEADLINE, tokio::net::TcpStream::connect(address)).await??;
    let (connection, driver) = tokio::time::timeout(
        DEADLINE,
        MultiplexedConnection::new_with_config(
            client.get_connection_info().redis_settings(),
            stream,
            config,
        ),
    )
    .await??;
    Ok((connection, Driver(tokio::spawn(driver))))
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

async fn qualify(endpoint: &str, root: &Path, pid: u32) -> Result<serde_json::Value, Error> {
    let (mut connection, _driver) = connect(endpoint, config()).await?;
    let info: String = redis::cmd("INFO")
        .arg("server")
        .query_async(&mut connection)
        .await?;
    assert!(
        info.lines()
            .any(|line| line.trim() == format!("process_id:{pid}")),
        "Peer is not the owned server child"
    );
    let pong: Value = redis::cmd("PING").query_async(&mut connection).await?;
    assert_eq!(pong, Value::SimpleString("PONG".into()));
    let binary_key = b"rustman:binary:\0\xff";
    let payload = b"\0\xffA\r\n";
    let _: () = redis::cmd("SET")
        .arg(binary_key.as_slice())
        .arg(payload.as_slice())
        .query_async(&mut connection)
        .await?;
    let _: () = redis::cmd("SET")
        .arg("rustman:empty")
        .arg(b"".as_slice())
        .query_async(&mut connection)
        .await?;
    let read: Value = redis::cmd("GET")
        .arg(binary_key.as_slice())
        .query_async(&mut connection)
        .await?;
    assert_eq!(read, Value::BulkString(payload.to_vec()));
    let values: Value = redis::cmd("MGET")
        .arg("rustman:empty")
        .arg("rustman:missing")
        .arg(binary_key.as_slice())
        .query_async(&mut connection)
        .await?;
    assert_eq!(
        values,
        Value::Array(vec![
            Value::BulkString(vec![]),
            Value::Nil,
            Value::BulkString(payload.to_vec())
        ])
    );
    let _: () = redis::cmd("SET")
        .arg("rustman:integer")
        .arg(i64::MAX - 1)
        .query_async(&mut connection)
        .await?;
    let integer: Value = redis::cmd("INCR")
        .arg("rustman:integer")
        .query_async(&mut connection)
        .await?;
    assert_eq!(integer, Value::Int(i64::MAX));
    let wrong_type = redis::cmd("HGET")
        .arg("rustman:integer")
        .arg("field")
        .query_async::<Value>(&mut connection)
        .await
        .unwrap_err();
    assert_eq!(wrong_type.code(), Some("WRONGTYPE"));
    for index in 0..32 {
        let _: () = redis::cmd("SET")
            .arg(format!("rustman:scan:{index}"))
            .arg("fixture")
            .query_async(&mut connection)
            .await?;
    }
    let mut cursor = 0_u64;
    let mut seen = BTreeSet::new();
    let mut pages = 0;
    loop {
        let (next, keys): (u64, Vec<Vec<u8>>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg("rustman:scan:*")
            .arg("COUNT")
            .arg(5)
            .query_async(&mut connection)
            .await?;
        pages += 1;
        assert!(pages <= 128 && keys.len() <= 128);
        seen.extend(keys);
        assert!(seen.len() <= 128);
        cursor = next;
        if cursor == 0 {
            break;
        }
    }
    assert_eq!(seen.len(), 32);

    // RESP2 PubSub has an unbounded internal queue. Qualify the public RESP3
    // push callback instead, with explicit bounded retention and overflow count.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<PushInfo>(4);
    let dropped = Arc::new(AtomicUsize::new(0));
    let overflow = dropped.clone();
    let push_config = config().set_push_sender(move |push: PushInfo| {
        if push.kind != PushKind::Message {
            return Ok(());
        }
        match tx.try_send(push) {
            Ok(()) => Ok(()),
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                overflow.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            Err(_) => Err(redis::aio::SendError),
        }
    });
    let (mut subscription, subscription_driver) =
        connect(&format!("{endpoint}?protocol=resp3"), push_config).await?;
    subscription.subscribe("rustman:events").await?;
    let count: i64 = redis::cmd("PUBLISH")
        .arg("rustman:events")
        .arg(payload.as_slice())
        .query_async(&mut connection)
        .await?;
    assert_eq!(count, 1);
    let message = tokio::time::timeout(DEADLINE, rx.recv())
        .await?
        .ok_or("Missing push")?;
    assert_eq!(
        message.data,
        vec![
            Value::BulkString(b"rustman:events".to_vec()),
            Value::BulkString(payload.to_vec())
        ]
    );
    for _ in 0..64 {
        let _: i64 = redis::cmd("PUBLISH")
            .arg("rustman:events")
            .arg("bounded")
            .query_async(&mut connection)
            .await?;
    }
    wait_for(|| dropped.load(Ordering::SeqCst) == 60).await?;
    assert_eq!(rx.len(), 4);
    while rx.try_recv().is_ok() {}
    subscription.unsubscribe("rustman:events").await?;
    let count: i64 = redis::cmd("PUBLISH")
        .arg("rustman:events")
        .arg("after unsubscribe")
        .query_async(&mut connection)
        .await?;
    assert_eq!(count, 0);
    assert!(tokio::time::timeout(Duration::from_millis(100), rx.recv())
        .await
        .is_err());
    drop(subscription_driver);
    assert!(redis::cmd("PING")
        .query_async::<Value>(&mut subscription)
        .await
        .is_err());
    assert_eq!(
        redis::cmd("PING")
            .query_async::<String>(&mut connection)
            .await?,
        "PONG"
    );

    let (mut blocking, blocking_driver) = connect(endpoint, config()).await?;
    let timeout = redis::cmd("BLPOP")
        .arg("rustman:never")
        .arg(0)
        .query_async::<Value>(&mut blocking)
        .await
        .unwrap_err();
    assert!(timeout.is_timeout());
    // Timeout does not cancel the server command; abort this exact driver.
    drop(blocking_driver);
    assert!(redis::cmd("PING")
        .query_async::<Value>(&mut blocking)
        .await
        .is_err());

    std::fs::write(root.join("stop-peer"), b"ready\n")?;
    wait_for(|| root.join("peer-restarted").exists()).await?;
    assert!(redis::cmd("SET")
        .arg("rustman:no-replay")
        .arg("must not arrive")
        .query_async::<Value>(&mut connection)
        .await
        .is_err());
    let (mut restarted, _restarted_driver) = connect(endpoint, config()).await?;
    assert_eq!(
        redis::cmd("GET")
            .arg("rustman:no-replay")
            .query_async::<Value>(&mut restarted)
            .await?,
        Value::Nil
    );
    assert_eq!(
        redis::cmd("PING")
            .query_async::<String>(&mut restarted)
            .await?,
        "PONG"
    );
    Ok(json!({
        "status": "passed",
        "ping": "PONG",
        "typed_values": "Exact binary key/value, distinct empty/nil, array and i64::MAX",
        "wrong_type": "WRONGTYPE retained",
        "scan": {"pages": pages, "unique_keys": seen.len(), "cursor_completed": true},
        "pubsub": {"protocol": "RESP3", "separate_connection": true, "capacity": 4, "overflow": dropped.load(Ordering::SeqCst), "unsubscribe": "No subsequent delivery"},
        "timeout": "Distinct timeout; exact blocking driver aborted",
        "restart": "Old connection rejected write; new connection saw no replay",
        "limitations": ["No product GUI/persistence qualification", "SCAN COUNT is a hint, not a hard reply-size cap", "No hostile-peer parser allocation claim", "No TLS/auth qualification", "RESP2 unbounded PubSub API is not admitted"]
    }))
}

fn main() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let endpoint = args.get(1).ok_or("Missing endpoint")?;
    let root = PathBuf::from(args.get(2).ok_or("Missing evidence directory")?);
    let pid: u32 = args.get(3).ok_or("Missing owned server PID")?.parse()?;
    if !endpoint.starts_with("redis://127.0.0.1:")
        || !root
            .canonicalize()?
            .starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?)
    {
        return Err("Use only the authorized loopback fixture and volume".into());
    }
    rustls_graviola::default_provider()
        .install_default()
        .map_err(|_| "TLS provider already installed")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(40), async {
            if args.get(4).map(String::as_str) == Some("pubsub") {
                redis_pubsub_qualification::qualify(endpoint, &root, pid).await
            } else {
                qualify(endpoint, &root, pid).await
            }
        })
        .await?
    });
    drop(runtime);
    std::fs::write(root.join("wire.json"), serde_json::to_vec_pretty(&result?)?)?;
    println!(
        "Redis typed commands, bounded RESP3 pushes and driver lifecycle qualification passed"
    );
    Ok(())
}
