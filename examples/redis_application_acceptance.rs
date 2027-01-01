//! Finite application ownership and Turso acceptance against an official loopback peer.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{ensure, Result};
use redis::{aio::MultiplexedConnection, AsyncConnectionConfig};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::{
        ProtocolDefinition, RedisDefinition, RedisOperation, RequestDefinition, SocketEncoding,
    },
    environment::{DynamicValues, TemplateContext},
    protocol::redis::*,
    redis::{self as policy, RedisService},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::redis::RedisAdapter;
use tokio_util::sync::CancellationToken;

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

async fn seed(endpoint: &str, pid: u32) -> Result<FixtureDriver> {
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
        AsyncConnectionConfig::new().set_response_timeout(Some(Duration::from_secs(2))),
    )
    .await?;
    let driver = FixtureDriver(Some(tokio::spawn(driver)));
    let info: String = redis::cmd("INFO")
        .arg("server")
        .query_async(&mut connection)
        .await?;
    ensure!(
        info.lines()
            .any(|line| line.trim() == format!("process_id:{pid}")),
        "Wrong peer owner"
    );
    for (key, value) in [
        (b"app:binary:\0\xff".to_vec(), vec![0, 255, 65, 10]),
        (b"app:empty".to_vec(), Vec::new()),
        (Vec::new(), b"empty key".to_vec()),
    ] {
        let _: () = redis::cmd("SET")
            .arg(key)
            .arg(value)
            .query_async(&mut connection)
            .await?;
    }
    let _: i64 = redis::cmd("HSET")
        .arg("app:hash")
        .arg("field")
        .arg("value")
        .query_async(&mut connection)
        .await?;
    for index in 0..40 {
        let _: () = redis::cmd("SET")
            .arg(format!("app:scan:{index}"))
            .arg("fixture")
            .query_async(&mut connection)
            .await?;
    }
    Ok(driver)
}

fn context(endpoint: &str) -> TemplateContext {
    TemplateContext::capture(
        [
            ("endpoint", endpoint),
            ("key", "6170703a62696e6172793a00ff"),
            ("count", "2"),
        ],
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    )
}

async fn persistence(root: &Path, draft: &RedisDefinition) -> Result<()> {
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let directory = root.join("storage");
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let definition =
        RequestDefinition::new("Redis authoring", ProtocolDefinition::Redis(draft.clone()));
    let saved = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Redis acceptance".into()).await?;
        let id = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(id, None).await?;
        let incomplete = RequestDefinition::new(
            "Incomplete Redis draft",
            ProtocolDefinition::Redis(RedisDefinition {
                key: "0ff?".into(),
                timeout_ms: "12?".into(),
                scan_count: "?".into(),
                ..draft.clone()
            }),
        );
        let incomplete_id = workspace.create_definition(incomplete.clone()).await?;
        workspace.save_request(incomplete_id, None).await?;
        Ok::<_, anyhow::Error>((workspace.workspace_id(), id, incomplete_id, incomplete))
    }
    .await;
    storage.close().await;
    let (workspace, request, incomplete_id, incomplete) = saved?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let reopened = async {
        let workspace = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        let reopened = workspace.opened_request(request)?;
        ensure!(reopened.definition == definition && !reopened.is_dirty);
        ensure!(workspace.opened_request(incomplete_id)?.definition == incomplete);
        let value = serde_json::to_value(&reopened.definition)?;
        let fields = value["protocol"]["input"]
            .as_object()
            .expect("Redis definition object");
        ensure!(fields.len() == 8 && !fields.contains_key("cursor"));
        let mut invalid = value;
        invalid["protocol"]["input"]["cursor"] = 42.into();
        ensure!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        ensure!(rustman_application::runner::request_support(&definition, None).is_err());
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    reopened
}

async fn closed(mut state: tokio::sync::watch::Receiver<RedisState>) -> Result<()> {
    tokio::time::timeout(
        Duration::from_secs(4),
        state.wait_for(|s| matches!(s, RedisState::Closed(_))),
    )
    .await??;
    Ok(())
}

async fn workflow(
    service: &RedisService,
    endpoint: &str,
    root: &Path,
) -> Result<Vec<&'static str>> {
    let context = context(endpoint);
    let mut draft = RedisDefinition {
        endpoint: "{{endpoint}}".into(),
        key: "{{key}}".into(),
        key_encoding: SocketEncoding::Hex,
        operation: RedisOperation::Get,
        scan_count: "{{count}}".into(),
        ..Default::default()
    };
    persistence(root, &draft).await?;
    let mut checks = vec!["Turso save/reopen preserves authored templates and incomplete numeric/hex drafts; cursor fields are rejected; Runner is not enabled"];
    let config = policy::prepare_connection(&draft, &context).map_err(anyhow::Error::msg)?;
    let client = service
        .connect(config.clone(), CancellationToken::new())
        .await?;
    let reply = client
        .read(
            policy::prepare_read(&draft, &context).map_err(anyhow::Error::msg)?,
            CancellationToken::new(),
        )
        .await?;
    ensure!(reply.reply == RedisReply::Value(RedisValue::Bytes(vec![0, 255, 65, 10])));
    let unresolved = RedisDefinition {
        key: "{{absent}}".into(),
        ..draft.clone()
    };
    ensure!(policy::prepare_read(&unresolved, &context).is_err());
    let ping = RedisDefinition {
        operation: RedisOperation::Ping,
        ..unresolved
    };
    ensure!(matches!(
        policy::prepare_read(&ping, &context).map_err(anyhow::Error::msg)?,
        RedisRead::Ping
    ));
    checks.push("Resolved binary key yields exact bytes; inactive key fields do not block PING");
    for (key, expected) in [
        (b"app:empty".to_vec(), RedisValue::Bytes(Vec::new())),
        (b"app:missing".to_vec(), RedisValue::Nil),
        (Vec::new(), RedisValue::Bytes(b"empty key".to_vec())),
    ] {
        ensure!(
            client
                .read(RedisRead::Get { key }, CancellationToken::new())
                .await?
                .reply
                == RedisReply::Value(expected)
        );
    }
    ensure!(
        matches!(client.read(RedisRead::Get {key:b"app:hash".to_vec()}, CancellationToken::new()).await?.reply,
        RedisReply::ServerError {code,..} if code=="WRONGTYPE")
    );
    ensure!(*client.state().borrow() == RedisState::Connected);
    checks.push("Empty value, missing key, empty key and WRONGTYPE remain distinct; server errors retain healthy connection");
    draft.operation = RedisOperation::Scan;
    draft.pattern = "app:scan:*".into();
    let scan = policy::prepare_read(&draft, &context).map_err(anyhow::Error::msg)?;
    let mut observation = client.read(scan.clone(), CancellationToken::new()).await?;
    let first = observation
        .next
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Fixture must span several SCAN pages"))?;
    let other = service
        .connect(config.clone(), CancellationToken::new())
        .await?;
    ensure!(other
        .next_page(first.clone(), scan.clone(), CancellationToken::new())
        .await
        .is_err());
    let changed = RedisRead::Scan {
        cursor: 0,
        pattern: b"different:*".to_vec(),
        count: 2,
    };
    ensure!(client
        .next_page(first.clone(), changed, CancellationToken::new())
        .await
        .is_err());
    let mut seen = BTreeSet::new();
    let mut pages = 0;
    loop {
        let RedisReply::ScanPage { cursor, keys } = &observation.reply else {
            anyhow::bail!("Expected SCAN page");
        };
        seen.extend(keys.iter().cloned());
        pages += 1;
        ensure!(pages < 128);
        if *cursor == 0 {
            ensure!(observation.next.is_none());
            break;
        }
        let next = observation.next.take().expect("Non-final page capability");
        observation = client
            .next_page(next.clone(), scan.clone(), CancellationToken::new())
            .await?;
        ensure!(client
            .next_page(next, scan.clone(), CancellationToken::new())
            .await
            .is_err());
    }
    ensure!(seen.len() == 40 && pages > 1);
    let fresh = client
        .read(scan.clone(), CancellationToken::new())
        .await?
        .next
        .expect("Multiple pages");
    client
        .read(RedisRead::Ping, CancellationToken::new())
        .await?;
    ensure!(client
        .next_page(fresh, scan.clone(), CancellationToken::new())
        .await
        .is_err());
    ensure!(client
        .read(
            RedisRead::Scan {
                cursor: 1,
                pattern: b"*".to_vec(),
                count: 2
            },
            CancellationToken::new()
        )
        .await
        .is_err());
    client.close().await?;
    closed(client.state()).await?;
    ensure!(client
        .next_page(first, scan, CancellationToken::new())
        .await
        .is_err());
    checks.push("Explicit SCAN pages complete exactly; changed input, another client, reused/old/closed page and arbitrary nonzero cursor cannot continue");
    let state = other.state();
    drop(other);
    closed(state).await?;
    checks.push("Dropping the last application client closes its socket without waiting for service shutdown");
    let held = service.connect(config, CancellationToken::new()).await?;
    service.shutdown().await?;
    closed(held.state()).await?;
    ensure!(held
        .read(RedisRead::Ping, CancellationToken::new())
        .await
        .is_err());
    ensure!(service
        .connect(
            RedisConfig {
                security: None,
                endpoint: endpoint.into(),
                timeout_ms: 2000
            },
            CancellationToken::new()
        )
        .await
        .is_err());
    checks.push("Shutdown drains retained clients and rejects new admission");
    Ok(checks)
}

async fn dropped_handshake() -> Result<()> {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let service = RedisService::new(RedisAdapter);
    let owner = service.clone();
    let config = RedisConfig {
        security: None,
        endpoint: format!("redis://{}/0", listener.local_addr()?),
        timeout_ms: 30000,
    };
    let connecting =
        tokio::spawn(async move { owner.connect(config, CancellationToken::new()).await });
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept()).await??;
    connecting.abort();
    let _ = connecting.await;
    tokio::time::timeout(Duration::from_secs(4), service.shutdown()).await??;
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut bytes)).await??;
    drop(stream);
    drop(listener);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(args.len() == 4 || (args.len() == 5 && args[4] == "--seed-only"));
    let endpoint = &args[1];
    let root = PathBuf::from(&args[2]);
    let pid = args[3].parse()?;
    ensure!(root
        .canonicalize()?
        .starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?));
    ensure!(
        RedisConfig {
            security: None,
            endpoint: endpoint.clone(),
            timeout_ms: 2000
        }
        .address()?
        .ip()
            == std::net::Ipv4Addr::LOCALHOST
    );
    let fixture = seed(endpoint, pid).await?;
    if args.len() == 5 {
        fixture.close().await;
        println!("Seeded the PID-verified disposable Redis fixture");
        return Ok(());
    }
    let service = RedisService::new(RedisAdapter);
    let result =
        tokio::time::timeout(Duration::from_secs(35), workflow(&service, endpoint, &root)).await;
    let cleanup = service.shutdown().await;
    fixture.close().await;
    cleanup?;
    let mut checks = result??;
    dropped_handshake().await?;
    checks.push("Dropped connect caller remains tracked through silent-handshake cancellation and acknowledged shutdown");
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"checks":checks,"shutdown":"acknowledged","scope":"Read-only application ownership and Turso; not GUI, TLS, auth or writes"}),
        )?,
    )?;
    Ok(())
}
