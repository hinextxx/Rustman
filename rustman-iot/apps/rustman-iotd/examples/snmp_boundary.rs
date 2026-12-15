//! Finite SNMP daemon acceptance with an independent upstream agent.
use async_snmp::{
    handler::{
        BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
    },
    Agent, DecodeConfig, Oid, Value, VarBind,
};
use rustman_iot_api::{
    snmp::{SnmpCommand, SnmpCompletion, SnmpConnection, SnmpReply, SnmpValueKind},
    BackendCommand, BackendFailureKind, BackendResult, DataValue, OperationKind, ProtocolId,
    SessionId, SimulatorProfile,
};
use rustman_iot_client::{ChildBackendClient, ClientError};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ROOT: &str = "1.3.6.1.4.1.99999";
const COMMUNITY: &str = "rustman-daemon-fixture-secret";

struct Table {
    values: OidTable<Value>,
    calls: Arc<AtomicUsize>,
}
impl MibHandler for Table {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(self
                .values
                .get(oid)
                .cloned()
                .map_or(GetResult::NoSuchObject, GetResult::Value))
        })
    }
    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(self
                .values
                .get_next(oid)
                .map_or(GetNextResult::EndOfMibView, |(oid, value)| {
                    GetNextResult::Value(VarBind::new(oid.clone(), value.clone()))
                }))
        })
    }
}

async fn connect(client: &mut ChildBackendClient, config: &SnmpConnection) -> Result<SessionId> {
    let command = BackendCommand::Connect {
        protocol: ProtocolId::Snmp,
        options: config.options()?,
    };
    assert!(!format!("{command:?}").contains(COMMUNITY));
    let BackendResult::Connected { session_id } = client.request(command).await? else {
        return Err("Expected SNMP session".into());
    };
    Ok(session_id)
}

async fn read(
    client: &mut ChildBackendClient,
    session: &SessionId,
    command: SnmpCommand,
) -> Result<SnmpReply> {
    let BackendResult::Operation(response) = client
        .request(BackendCommand::Execute {
            session_id: session.clone(),
            request: command.request()?,
        })
        .await?
    else {
        return Err("Expected SNMP observation".into());
    };
    Ok(SnmpReply::decode(&response.value)?)
}

#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn exercise(
    client: &mut ChildBackendClient,
    config: &SnmpConnection,
    calls: &AtomicUsize,
) -> Result<()> {
    let BackendResult::Protocols(protocols) = client.request(BackendCommand::ListProtocols).await?
    else {
        return Err("Missing protocol inventory".into());
    };
    assert!(protocols.contains(&ProtocolId::Snmp));
    let mut invalid = config.options()?;
    let mut fields = serde_json::to_value(config)?;
    fields["security_model"] = "v3".into();
    invalid
        .endpoint
        .options
        .insert("snmp_v2c".into(), fields.to_string());
    let error = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Snmp,
            options: invalid,
        })
        .await
        .expect_err("Reject unqualified security");
    assert!(!error.to_string().contains(COMMUNITY));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let session = connect(client, config).await?;
    let get = SnmpCommand::Get {
        oids: vec![format!("{ROOT}.1"), format!("{ROOT}.99")],
    };
    let reply = read(client, &session, get.clone()).await?;
    assert_eq!(reply.completion, SnmpCompletion::Complete);
    assert_eq!(reply.bindings[0].value, DataValue::Unsigned(u64::MAX - 1));
    assert_eq!(reply.bindings[1].kind, SnmpValueKind::NoSuchObject);
    assert!(reply.bindings[0].received_unix_ms > 0);
    let next = read(
        client,
        &session,
        SnmpCommand::GetNext {
            oids: vec![format!("{ROOT}.1")],
        },
    )
    .await?;
    assert_eq!(next.bindings[0].oid, format!("{ROOT}.2"));
    let bulk = read(
        client,
        &session,
        SnmpCommand::GetBulk {
            oids: vec![ROOT.into()],
            repetitions: 3,
        },
    )
    .await?;
    assert_eq!(bulk.bindings.len(), 3);
    let walk = read(
        client,
        &session,
        SnmpCommand::Walk {
            root: ROOT.into(),
            rows: 64,
            pages: 8,
        },
    )
    .await?;
    assert_eq!(walk.bindings.len(), 32);
    assert_eq!(walk.completion, SnmpCompletion::Complete);
    let limited = read(
        client,
        &session,
        SnmpCommand::Walk {
            root: ROOT.into(),
            rows: 3,
            pages: 8,
        },
    )
    .await?;
    assert_eq!(limited.completion, SnmpCompletion::RowLimit);
    let before = calls.load(Ordering::Relaxed);
    for variant in 0..3 {
        let mut request = get.request()?;
        match variant {
            0 => request.operation = OperationKind::Write,
            1 => request.quantity = Some(1),
            _ => {
                request.options.insert("unknown".into(), DataValue::Null);
            }
        }
        let error = client
            .request(BackendCommand::Execute {
                session_id: session.clone(),
                request,
            })
            .await
            .expect_err("Reject ambiguous command");
        assert!(!error.to_string().contains(COMMUNITY));
    }
    assert_eq!(calls.load(Ordering::Relaxed), before);
    assert!(client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: SimulatorProfile::new(ProtocolId::Snmp, "127.0.0.1:0")
        })
        .await
        .is_err());
    client
        .request(BackendCommand::Disconnect {
            session_id: session.clone(),
        })
        .await?;
    let error = client
        .request(BackendCommand::Execute {
            session_id: session,
            request: get.request()?,
        })
        .await
        .expect_err("Reject stale session");
    assert!(matches!(
        error,
        ClientError::Backend {
            kind: BackendFailureKind::SessionUnavailable,
            ..
        }
    ));
    println!("PASS: daemon inventory, credential-safe rejection, exact GET/NEXT/BULK/walk/limits, no-traffic validation, stale session");
    Ok(())
}

async fn cancel(path: &str) -> Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let mut client = ChildBackendClient::spawn(path)?;
    let result = async {
        let session = connect(
            &mut client,
            &SnmpConnection {
                host: "127.0.0.1".into(),
                port: socket.local_addr()?.port(),
                community: COMMUNITY.into(),
                timeout_ms: 500,
            },
        )
        .await?;
        let command = BackendCommand::Execute {
            session_id: session,
            request: SnmpCommand::Get {
                oids: vec![format!("{ROOT}.1")],
            }
            .request()?,
        };
        let mut buffer = [0_u8; 4096];
        let (pending, observed) = tokio::join!(
            timeout(Duration::from_millis(100), client.request(command)),
            timeout(Duration::from_secs(1), socket.recv_from(&mut buffer))
        );
        assert!(pending.is_err());
        let (_, source) = observed??;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(source)
    }
    .await;
    // A canceled IPC read leaves a late response; dispose of its owner, never reuse it.
    client.shutdown().await?;
    let source = result?;
    let mut buffer = [0_u8; 4096];
    assert!(
        timeout(Duration::from_millis(600), socket.recv_from(&mut buffer))
            .await
            .is_err()
    );
    drop(UdpSocket::bind(source).await?);
    println!("PASS: canceled pending IPC operation retires its process and UDP socket without retry/replay");
    Ok(())
}

async fn qualify() -> Result<()> {
    let output = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .canonicalize()?
        .join(format!("snmp-daemon-{}", std::process::id()));
    if !output.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped evidence required".into());
    }
    std::fs::create_dir(&output)?;
    let calls = Arc::new(AtomicUsize::new(0));
    let mut values = OidTable::new();
    for index in 1..=32_u64 {
        values.insert(
            format!("{ROOT}.{index}").parse()?,
            Value::Counter64(u64::MAX - index),
        );
    }
    let agent = Arc::new(
        Agent::builder()
            .bind("127.0.0.1:0")
            .community(COMMUNITY)
            .handler(
                ROOT.parse()?,
                Arc::new(Table {
                    values,
                    calls: calls.clone(),
                }),
            )
            .without_builtin_handlers()
            .allow_all_access()
            .decode_config(DecodeConfig::STRICT)
            .max_concurrent_requests(Some(4))
            .build()
            .await?,
    );
    let address = agent.local_addr();
    let task = tokio::spawn({
        let agent = agent.clone();
        async move { agent.run().await }
    });
    let path = std::env::var("RUSTMAN_IOTD_PATH")?;
    let mut client = ChildBackendClient::spawn(&path)?;
    let result = exercise(
        &mut client,
        &SnmpConnection {
            host: "127.0.0.1".into(),
            port: address.port(),
            community: COMMUNITY.into(),
            timeout_ms: 1000,
        },
        &calls,
    )
    .await;
    client.shutdown().await?;
    agent.cancel();
    task.await??;
    drop(agent);
    drop(UdpSocket::bind(address).await?);
    result?;
    cancel(&path).await?;
    std::fs::write(output.join("result.txt"), "PASS: independent upstream-agent/daemon reads, bounded observations, redaction, invalid-command no-traffic, inactive unsupported service, stale session, canceled owner disposal and port release. Internal loopback only.\n")?;
    println!("Evidence: {}", output.display());
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--agent-fixture") {
        return timeout(Duration::from_mins(10), fixture()).await?;
    }
    timeout(Duration::from_secs(20), qualify()).await?
}

async fn fixture() -> Result<()> {
    use std::io::Write;
    use tokio::io::AsyncReadExt;
    let mut values = OidTable::new();
    for index in 1..=32_u64 {
        values.insert(
            format!("{ROOT}.{index}").parse()?,
            Value::Counter64(u64::MAX - index),
        );
    }
    let agent = Arc::new(
        Agent::builder()
            .bind("127.0.0.1:0")
            .community(COMMUNITY)
            .handler(
                ROOT.parse()?,
                Arc::new(Table {
                    values,
                    calls: Arc::new(AtomicUsize::new(0)),
                }),
            )
            .without_builtin_handlers()
            .allow_all_access()
            .decode_config(DecodeConfig::STRICT)
            .max_concurrent_requests(Some(4))
            .build()
            .await?,
    );
    let address = agent.local_addr();
    let task = tokio::spawn({
        let agent = agent.clone();
        async move { agent.run().await }
    });
    println!("{address}");
    std::io::stdout().flush()?;
    let mut input = [0_u8; 1];
    let result = tokio::io::stdin().read(&mut input).await;
    agent.cancel();
    task.await??;
    drop(agent);
    drop(UdpSocket::bind(address).await?);
    result?;
    Ok(())
}
