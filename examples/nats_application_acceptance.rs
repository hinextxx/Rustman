//! Finite application/persistence workflow against the authorized official loopback peer.
use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::{ensure, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::{
        InputRow, NatsDefinition, NatsSubscriptionDefinition, PayloadEncoding, ProtocolDefinition,
        RequestDefinition,
    },
    environment::{DynamicValues, TemplateContext},
    nats::{self, NatsClient, NatsInbox, NatsService, NatsTranscript, SendKind},
    protocol::nats::*,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::nats::NatsAdapter;
use tokio_util::sync::CancellationToken;

fn context(endpoint: &str) -> TemplateContext {
    TemplateContext::capture(
        [
            ("endpoint", endpoint),
            ("subject", "rustman.application.data"),
        ],
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    )
}

async fn execute(client: &NatsClient, command: NatsCommand) -> Result<NatsOutcome, NatsError> {
    client.execute(command, CancellationToken::new()).await
}

async fn message(inbox: &mut NatsInbox) -> Result<NatsMessage> {
    tokio::time::timeout(Duration::from_secs(3), inbox.recv())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Inbox closed before the expected message"))
}

async fn closed(mut state: tokio::sync::watch::Receiver<NatsState>) -> Result<()> {
    tokio::time::timeout(
        Duration::from_secs(5),
        state.wait_for(|s| matches!(s, NatsState::Closed(_))),
    )
    .await??;
    Ok(())
}

async fn persistence(root: &std::path::Path, draft: &NatsDefinition) -> Result<()> {
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let directory = root.join("storage");
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let definition =
        RequestDefinition::new("NATS authoring", ProtocolDefinition::Nats(draft.clone()));
    let saved = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "NATS acceptance".into()).await?;
        let id = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(id, None).await?;
        Ok::<_, anyhow::Error>((workspace.workspace_id(), id))
    }
    .await;
    storage.close().await;
    let (workspace, request) = saved?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let reopened = async {
        let workspace = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        let reopened = workspace.opened_request(request)?;
        ensure!(reopened.definition == definition && !reopened.is_dirty);
        let value = serde_json::to_value(&reopened.definition)?;
        let fields = value["protocol"]["input"]
            .as_object()
            .expect("NATS definition object");
        ensure!(
            fields.len() == 8
                && !fields.contains_key("connected")
                && !fields.contains_key("generation")
        );
        let mut invalid = value.clone();
        invalid["protocol"]["input"]["session_id"] = 42.into();
        ensure!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        ensure!(rustman_application::runner::request_support(&definition, None).is_err());
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    reopened
}

#[tokio::main]
async fn main() -> Result<()> {
    let endpoint = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("Missing endpoint"))?;
    let root = PathBuf::from(
        std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("Missing receipt directory"))?,
    );
    let address: std::net::SocketAddr = endpoint
        .strip_prefix("nats://")
        .ok_or_else(|| anyhow::anyhow!("NATS only"))?
        .parse()?;
    ensure!(address.ip() == std::net::Ipv4Addr::LOCALHOST);
    ensure!(root
        .canonicalize()?
        .starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?));
    let service = NatsService::new(NatsAdapter);
    let result = tokio::time::timeout(
        Duration::from_secs(40),
        workflow(&service, &endpoint, &root),
    )
    .await;
    let cleanup = service.shutdown().await;
    cleanup?;
    let checks = result??;
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "checks": checks, "scope": "Application ownership, exact bytes and Turso; not native GUI or TLS", "shutdown": "acknowledged"
        }))?,
    )?;
    Ok(())
}

async fn workflow(
    service: &NatsService,
    endpoint: &str,
    root: &std::path::Path,
) -> Result<Vec<&'static str>> {
    let context = context(endpoint);
    let mut draft = NatsDefinition {
        endpoint: "{{endpoint}}".into(),
        subject: "{{subject}}".into(),
        payload: "00 FF 41 0A".into(),
        payload_encoding: PayloadEncoding::Hex,
        headers: vec![
            InputRow {
                enabled: true,
                key: "X-Tag".into(),
                value: "first".into(),
            },
            InputRow {
                enabled: true,
                key: "X-Tag".into(),
                value: "second".into(),
            },
            InputRow {
                enabled: false,
                key: "Disabled".into(),
                value: "not sent".into(),
            },
        ],
        subscriptions: vec![NatsSubscriptionDefinition {
            subject: "rustman.application.*".into(),
            queue_group: String::new(),
        }],
        ..Default::default()
    };
    persistence(root, &draft).await?;
    let mut checks = vec!["Native Turso save/reopen preserves templates, binary editing input, ordered headers and subscription definitions without live state"];
    let malformed = NatsDefinition {
        payload: "not completed hex".into(),
        ..draft.clone()
    };
    ensure!(malformed.validate_for_save().is_ok());
    ensure!(nats::prepare_send(&malformed, SendKind::Publish, &context).is_err());
    let unresolved = NatsDefinition {
        subject: "{{missing}}".into(),
        ..draft.clone()
    };
    ensure!(nats::prepare_send(&unresolved, SendKind::Publish, &context).is_err());
    let oversized = NatsDefinition {
        payload: "x".repeat(65_537),
        payload_encoding: PayloadEncoding::Text,
        ..draft.clone()
    };
    ensure!(oversized.validate_for_save().is_ok());
    ensure!(nats::prepare_send(&oversized, SendKind::Publish, &context).is_err());
    checks.push("Incomplete drafts remain saveable; unresolved templates, invalid Hex and oversized wire payloads fail execution admission");

    let config = nats::prepare_connection(&draft, &context).map_err(anyhow::Error::msg)?;
    let (client, mut inbox) = service
        .connect(config.clone(), CancellationToken::new())
        .await?;
    let subscription =
        nats::prepare_subscription("row-1".into(), &draft.subscriptions[0], &context)
            .map_err(anyhow::Error::msg)?;
    let NatsOutcome::Subscribed(first) = execute(&client, subscription.clone()).await? else {
        anyhow::bail!("Missing handle")
    };
    let publish =
        nats::prepare_send(&draft, SendKind::Publish, &context).map_err(anyhow::Error::msg)?;
    ensure!(execute(&client, publish.clone()).await? == NatsOutcome::Published);
    let received = message(&mut inbox).await?;
    ensure!(received.payload == [0, 255, 65, 10]);
    ensure!(received.subject == "rustman.application.data");
    ensure!(received.headers.len() == 2);
    ensure!(
        received
            .headers
            .iter()
            .map(|(_, value)| value.as_str())
            .collect::<Vec<_>>()
            == ["first", "second"]
    );
    ensure!(client.accepts(&received));
    checks.push("Resolved publish delivers exact binary bytes and duplicate headers through a wildcard subscription");

    let mut retained = NatsTranscript::default();
    for _ in 0..MAX_NATS_MESSAGES + 3 {
        retained.push(received.clone())?;
    }
    ensure!(retained.messages().len() == MAX_NATS_MESSAGES && retained.evicted() == 3);
    let mut large = received.clone();
    large.payload = vec![0; MAX_NATS_PAYLOAD + 1];
    ensure!(retained.push(large) == Err(NatsError::OversizedMessage));
    ensure!(retained.evicted() == 3);
    retained.clear();
    ensure!(retained.messages().is_empty() && retained.evicted() == 0);
    checks.push("Transcript bounds 32 exact messages, reports eviction, rejects oversized input and clears atomically");

    execute(&client, publish.clone()).await?;
    execute(
        &client,
        NatsCommand::Unsubscribe {
            subscription: first.clone(),
        },
    )
    .await?;
    ensure!(!client.accepts(&received));
    let NatsOutcome::Subscribed(second) = execute(&client, subscription.clone()).await? else {
        anyhow::bail!("Missing replacement")
    };
    ensure!(second != first);
    ensure!(matches!(
        execute(
            &client,
            NatsCommand::Unsubscribe {
                subscription: first
            }
        )
        .await,
        Err(NatsError::Invalid(_))
    ));
    draft.payload = "42".into();
    execute(
        &client,
        nats::prepare_send(&draft, SendKind::Publish, &context).map_err(anyhow::Error::msg)?,
    )
    .await?;
    let current = message(&mut inbox).await?;
    ensure!(current.subscription == Some(second) && current.payload == [0x42]);
    checks.push("Unsubscribe fences queued old messages and stale handles before a same-row subscription replacement");

    let (responder, mut replies) = service
        .connect(config.clone(), CancellationToken::new())
        .await?;
    execute(
        &responder,
        NatsCommand::Subscribe {
            id: "responder".into(),
            subject: "rustman.application.request".into(),
            queue_group: Some("workers".into()),
        },
    )
    .await?;
    draft.subject = "rustman.application.request".into();
    let command =
        nats::prepare_send(&draft, SendKind::Request, &context).map_err(anyhow::Error::msg)?;
    let reply_work = async {
        let incoming = message(&mut replies).await?;
        execute(
            &responder,
            NatsCommand::Publish {
                subject: incoming
                    .reply
                    .ok_or_else(|| anyhow::anyhow!("Missing reply subject"))?,
                reply: None,
                headers: vec![],
                payload: vec![0, 128, 255],
            },
        )
        .await?;
        Ok::<_, anyhow::Error>(())
    };
    let (reply, responded) = tokio::join!(execute(&client, command), reply_work);
    responded?;
    ensure!(
        matches!(reply?, NatsOutcome::Reply(message) if message.payload == [0, 128, 255] && message.subscription.is_none())
    );
    draft.subject = "rustman.no.responders".into();
    ensure!(
        execute(
            &client,
            nats::prepare_send(&draft, SendKind::Request, &context).map_err(anyhow::Error::msg)?
        )
        .await
            == Err(NatsError::NoResponders)
    );
    ensure!(*client.state().borrow() == NatsState::Connected);
    draft.reply = "explicit.reply".into();
    ensure!(nats::prepare_send(&draft, SendKind::Request, &context).is_err());
    checks.push("Request replies preserve binary bytes; NoResponders stays connected; manual Reply cannot be silently ignored by Request");

    let stopped = responder.state();
    drop(replies);
    drop(responder);
    closed(stopped).await?;
    checks.push("Dropping both application client and inbox closes the retained transport lease");
    client.close().await?;
    ensure!(client.subscriptions().is_empty() && !client.accepts(&current));
    closed(client.state()).await?;
    checks.push(
        "Explicit disconnect acknowledges runtime cleanup and clears live subscription admission",
    );

    let (client, inbox) = service
        .connect(config.clone(), CancellationToken::new())
        .await?;
    let state = client.state();
    service.shutdown().await?;
    closed(state).await?;
    ensure!(matches!(
        service.connect(config, CancellationToken::new()).await,
        Err(NatsError::Closed)
    ));
    drop(inbox);
    drop(client);
    checks.push("Host shutdown closes still-retained clients and rejects every later connection");

    // This deliberately silent TCP peer proves pending connect cancellation, not a NATS implementation.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let config = NatsConfig {
        endpoint: format!("nats://{}", silent.local_addr()?),
        timeout_ms: 30_000,
        security: None,
    };
    let closing = NatsService::new(NatsAdapter);
    let (accepted, accept) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let (mut socket, _) = silent.accept().await?;
        let _ = accepted.send(());
        let mut byte = [0];
        ensure!(socket.read(&mut byte).await? == 0);
        Ok::<_, anyhow::Error>(())
    });
    let admitted = closing.clone();
    let task =
        tokio::spawn(async move { admitted.connect(config, CancellationToken::new()).await });
    tokio::time::timeout(Duration::from_secs(3), accept).await??;
    task.abort();
    ensure!(matches!(task.await, Err(error) if error.is_cancelled()));
    tokio::time::timeout(Duration::from_secs(5), closing.shutdown()).await??;
    tokio::time::timeout(Duration::from_secs(3), peer).await???;
    checks.push("Dropped pending-connect caller retains cleanup ownership; host shutdown waits for the silent peer socket to close");
    Ok(checks)
}
