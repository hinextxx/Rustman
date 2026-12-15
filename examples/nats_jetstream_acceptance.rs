//! Finite application/adapter acceptance; the independent official fixture provisions topology.
use std::{path::PathBuf, time::Duration};

use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::{
        NatsDefinition, NatsJetStreamDefinition, PayloadEncoding, ProtocolDefinition,
        RequestDefinition,
    },
    environment::{DynamicValues, TemplateContext},
    nats::{NatsClient, NatsService},
    protocol::nats::*,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::nats::NatsAdapter;
use tokio_util::sync::CancellationToken;

type Error = Box<dyn std::error::Error + Send + Sync>;

fn config(endpoint: &str, timeout_ms: u32) -> NatsConfig {
    NatsConfig {
        endpoint: endpoint.into(),
        timeout_ms,
        security: None,
    }
}
fn publish(payload: Vec<u8>, id: Option<&str>) -> NatsCommand {
    NatsCommand::JetStreamPublish {
        stream: "RUSTMAN_OWNED".into(),
        subject: "rustman.owned.js.data".into(),
        message_id: id.map(str::to_owned),
        headers: vec![("X-Rustman".into(), "finite".into())],
        payload,
    }
}
fn fetch(consumer: &str, count: usize) -> NatsCommand {
    NatsCommand::JetStreamFetch {
        stream: "RUSTMAN_OWNED".into(),
        consumer: consumer.into(),
        max_messages: count,
    }
}
async fn execute(client: &NatsClient, command: NatsCommand) -> Result<NatsOutcome, NatsError> {
    client.execute(command, CancellationToken::new()).await
}
async fn pull(client: &NatsClient, count: usize) -> Result<Vec<NatsDelivery>, Error> {
    let NatsOutcome::JetStreamFetched(rows) = execute(client, fetch("reader", count)).await? else {
        return Err("Expected fetched deliveries".into());
    };
    Ok(rows)
}
async fn ack(client: &NatsClient, delivery: &NatsDelivery) -> Result<NatsOutcome, NatsError> {
    execute(
        client,
        NatsCommand::JetStreamAck {
            delivery: delivery.handle.clone(),
        },
    )
    .await
}
async fn closed(client: &NatsClient) -> Result<(), Error> {
    let mut state = client.state();
    tokio::time::timeout(
        Duration::from_secs(5),
        state.wait_for(|s| matches!(s, NatsState::Closed(_))),
    )
    .await??;
    Ok(())
}

fn record(checks: &mut Vec<&'static str>, name: &'static str) {
    eprintln!("Passed: {name}");
    checks.push(name);
}

async fn saved_draft(
    root: &std::path::Path,
    endpoint: &str,
) -> Result<(NatsDefinition, TemplateContext), Error> {
    let context = TemplateContext::capture(
        [
            ("stream", "RUSTMAN_OWNED"),
            ("consumer", "reader"),
            ("message_id", "explicit-id"),
        ],
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    );
    let draft = NatsDefinition {
        endpoint: endpoint.into(),
        subject: "rustman.owned.js.data".into(),
        payload: "00 FF 0D 0A 41".into(),
        payload_encoding: PayloadEncoding::Hex,
        headers: vec![rustman_application::domain::request::InputRow {
            enabled: true,
            key: "X-Rustman".into(),
            value: "finite".into(),
        }],
        jetstream: Some(NatsJetStreamDefinition {
            stream: "{{stream}}".into(),
            consumer: "{{consumer}}".into(),
            message_id: "{{message_id}}".into(),
            max_messages: 4,
        }),
        ..Default::default()
    };
    let definition = RequestDefinition::new(
        "Explicit JetStream",
        ProtocolDefinition::Nats(draft.clone()),
    );
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let directory = root.join("jetstream-workspace");
    std::fs::create_dir(&directory)?;
    let path = directory.join("workspace.db");
    let storage = TursoStorageClient::create_new(&worker, &path, StorageLimits::default()).await?;
    let saved = async {
        let mut workspace = DesktopWorkspace::create(
            std::sync::Arc::new(storage.clone()),
            "JetStream acceptance".into(),
        )
        .await?;
        let id = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(id, None).await?;
        for policy in [
            rustman_application::exchange::CredentialPolicy::Exclude,
            rustman_application::exchange::CredentialPolicy::Include,
        ] {
            let exported: serde_json::Value =
                serde_json::from_str(&workspace.export_collections(policy).await?)?;
            let decoded: RequestDefinition =
                serde_json::from_value(exported["requests"][0]["definition"].clone())?;
            assert!(decoded == definition);
        }
        Ok::<_, Error>((workspace.workspace_id(), id))
    }
    .await;
    storage.close().await;
    let (workspace, id) = saved?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &path, StorageLimits::default()).await?;
    let reopened = async {
        let workspace =
            DesktopWorkspace::load(workspace, std::sync::Arc::new(storage.clone())).await?;
        let reopened = workspace.opened_request(id)?;
        assert!(reopened.definition == definition && !reopened.is_dirty);
        let value = serde_json::to_value(&reopened.definition)?;
        assert_eq!(
            value["protocol"]["input"]["jetstream"]
                .as_object()
                .unwrap()
                .len(),
            4
        );
        let mut invalid = value.clone();
        invalid["protocol"]["input"]["jetstream"]["delivery_id"] = 1.into();
        assert!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        Ok::<_, Error>(())
    }
    .await;
    storage.close().await;
    reopened?;
    let mut incomplete = draft.clone();
    incomplete.payload = "unfinished hex".into();
    assert!(incomplete.validate_for_save().is_ok());
    assert!(rustman_application::nats::prepare_jetstream_publish(&incomplete, &context).is_err());
    assert!(rustman_application::nats::prepare_jetstream_fetch(&incomplete, &context).is_ok());
    incomplete = draft.clone();
    incomplete.reply = "manual.reply".into();
    assert!(rustman_application::nats::prepare_jetstream_publish(&incomplete, &context).is_err());
    incomplete = draft.clone();
    incomplete.jetstream.as_mut().unwrap().stream = "{{unknown}}".into();
    assert!(rustman_application::nats::prepare_jetstream_fetch(&incomplete, &context).is_err());
    Ok((draft, context))
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let endpoint = std::env::args().nth(1).ok_or("Missing fixture endpoint")?;
    let root = PathBuf::from(std::env::args().nth(2).ok_or("Missing evidence root")?);
    let address: std::net::SocketAddr = endpoint
        .strip_prefix("nats://")
        .ok_or("Expected plaintext fixture")?
        .parse()?;
    if address.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?)
    {
        return Err("Only authorized loopback/volume fixtures are allowed".into());
    }
    let service = NatsService::new(NatsAdapter);
    let (draft, context) = saved_draft(&root, &endpoint).await?;
    let (client, _inbox) = service
        .connect(config(&endpoint, 1000), CancellationToken::new())
        .await?;
    let mut checks = Vec::new();
    record(
        &mut checks,
        "Real Turso save/reopen and exchange retain only JetStream draft fields; schema rejects live authority",
    );
    record(
        &mut checks,
        "Template and exact-payload preparation; incomplete payload does not block fetch, manual reply and unresolved scope are rejected",
    );
    eprintln!("Fetching empty consumer");
    assert!(pull(&client, 1).await?.is_empty());
    for command in [fetch("bad.name", 1), fetch("reader", 0), fetch("reader", 5)] {
        assert!(matches!(
            execute(&client, command).await,
            Err(NatsError::Invalid(_))
        ));
    }
    assert_eq!(
        execute(&client, fetch("missing", 1)).await,
        Err(NatsError::JetStreamUnavailable)
    );
    for name in ["noack", "backoff"] {
        assert!(matches!(
            execute(&client, fetch(name, 1)).await,
            Err(NatsError::Invalid(_))
        ));
    }
    assert_eq!(*client.state().borrow(), NatsState::Connected);
    record(
        &mut checks,
        "Empty bounded fetch; invalid ranges, missing and unsupported consumers never provision or close a healthy session",
    );

    let payload = vec![0, 255, 13, 10, 65];
    let NatsOutcome::JetStreamPublished(first) = execute(
        &client,
        rustman_application::nats::prepare_jetstream_publish(&draft, &context)?,
    )
    .await?
    else {
        return Err("Publish ACK missing".into());
    };
    assert_eq!(first.stream, "RUSTMAN_OWNED");
    assert!(!first.duplicate);
    let NatsOutcome::JetStreamPublished(duplicate) =
        execute(&client, publish(payload.clone(), Some("explicit-id"))).await?
    else {
        return Err("Duplicate ACK missing".into());
    };
    assert_eq!(duplicate.sequence, first.sequence);
    assert!(duplicate.duplicate);
    let NatsOutcome::JetStreamFetched(rows) = execute(
        &client,
        rustman_application::nats::prepare_jetstream_fetch(&draft, &context)?,
    )
    .await?
    else {
        return Err("Expected prepared fetch result".into());
    };
    assert_eq!(rows.len(), 1);
    let first_delivery = &rows[0];
    assert_eq!(first_delivery.message.payload, payload);
    assert_eq!(first_delivery.stream_sequence, first.sequence);
    assert_eq!(first_delivery.delivery_count, 1);
    assert!(first_delivery.message.reply.is_none());
    assert!(
        first_delivery
            .message
            .headers
            .contains(&("X-Rustman".into(), "finite".into()))
    );
    record(
        &mut checks,
        "Explicit stream-bound publish confirmation and duplicate ID; binary delivery metadata without editable ACK inbox",
    );

    let (other, _other_inbox) = service
        .connect(config(&endpoint, 1000), CancellationToken::new())
        .await?;
    assert!(matches!(
        ack(&other, first_delivery).await,
        Err(NatsError::Invalid(_))
    ));
    assert_eq!(*other.state().borrow(), NatsState::Connected);
    assert_eq!(
        ack(&client, first_delivery).await?,
        NatsOutcome::JetStreamAcknowledged(first_delivery.handle.clone())
    );
    assert!(matches!(
        ack(&client, first_delivery).await,
        Err(NatsError::Invalid(_))
    ));
    assert!(pull(&client, 1).await?.is_empty());
    other.close().await?;
    record(
        &mut checks,
        "Cross-connection and repeated ACK identities rejected; explicit ACK confirmed once",
    );

    execute(&client, publish(b"redeliver".to_vec(), None)).await?;
    let old = pull(&client, 1).await?.remove(0);
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let redelivered = pull(&client, 1).await?.remove(0);
    assert_eq!(redelivered.stream_sequence, old.stream_sequence);
    assert!(redelivered.delivery_count >= 2);
    assert_ne!(redelivered.handle, old.handle);
    assert!(matches!(
        ack(&client, &old).await,
        Err(NatsError::Invalid(_))
    ));
    ack(&client, &redelivered).await?;
    record(
        &mut checks,
        "Unacknowledged delivery redelivers; expired original handle cannot ACK its replacement",
    );

    for _ in 0..3 {
        execute(&client, publish(vec![77; 3500], None)).await?;
    }
    let limited = pull(&client, 4).await?;
    assert_eq!(limited.len(), 3);
    for row in &limited {
        assert_eq!(row.message.payload.len(), 3500);
        ack(&client, row).await?;
    }
    for _ in 0..8 {
        execute(&client, publish(vec![8], None)).await?;
    }
    let mut retained = pull(&client, 4).await?;
    retained.extend(pull(&client, 4).await?);
    assert_eq!(retained.len(), MAX_NATS_DELIVERIES);
    assert!(matches!(
        execute(&client, fetch("reader", 1)).await,
        Err(NatsError::Invalid(_))
    ));
    for row in &retained {
        ack(&client, row).await?;
    }
    assert!(pull(&client, 1).await?.is_empty());
    record(
        &mut checks,
        "Fetch count and per-message retention bounds; eight retained ACK authorities bound local memory",
    );

    let mut reserved = publish(vec![], None);
    if let NatsCommand::JetStreamPublish { headers, .. } = &mut reserved {
        headers.push(("nats-expected-stream".into(), "other".into()));
    }
    assert!(matches!(
        execute(&client, reserved).await,
        Err(NatsError::Invalid(_))
    ));
    assert!(matches!(
        execute(&client, publish(vec![0; 16_384], None)).await,
        Err(NatsError::Invalid(_))
    ));
    assert_eq!(*client.state().borrow(), NatsState::Connected);
    record(
        &mut checks,
        "Reserved header shadowing and advertised payload overflow fail before publish admission",
    );

    let (observer, mut observations) = service
        .connect(config(&endpoint, 1000), CancellationToken::new())
        .await?;
    execute(
        &observer,
        NatsCommand::Subscribe {
            id: "relay".into(),
            subject: "rustman.owned.js.relay".into(),
            queue_group: None,
        },
    )
    .await?;
    let relay_command = || NatsCommand::JetStreamPublish {
        stream: "RUSTMAN_OWNED".into(),
        subject: "rustman.owned.js.relay".into(),
        message_id: None,
        headers: vec![],
        payload: b"no-ack".to_vec(),
    };
    let (uncertain, _uncertain_inbox) = service
        .connect(config(&endpoint, 300), CancellationToken::new())
        .await?;
    assert_eq!(
        execute(&uncertain, relay_command()).await,
        Err(NatsError::Timeout)
    );
    closed(&uncertain).await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), observations.recv())
            .await?
            .ok_or("Missing uncertain publish")?
            .payload,
        b"no-ack"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(400), observations.recv())
            .await
            .is_err()
    );
    record(
        &mut checks,
        "Missing publish ACK closes the owned runtime and reports unknown delivery without replay",
    );

    let (cancelled, _cancelled_inbox) = service
        .connect(config(&endpoint, 2000), CancellationToken::new())
        .await?;
    let token = CancellationToken::new();
    let task_client = cancelled.clone();
    let task_token = token.clone();
    let command = relay_command();
    let job = tokio::spawn(async move { task_client.execute(command, task_token).await });
    tokio::time::timeout(Duration::from_secs(2), observations.recv())
        .await?
        .ok_or("Missing admitted cancelled publish")?;
    token.cancel();
    assert_eq!(job.await?, Err(NatsError::Cancelled));
    closed(&cancelled).await?;
    assert!(
        tokio::time::timeout(Duration::from_millis(400), observations.recv())
            .await
            .is_err()
    );
    record(
        &mut checks,
        "Cancellation after publish admission awaits cleanup; no hidden reconnect or republish",
    );

    execute(&client, publish(b"survive-close-unacked".to_vec(), None)).await?;
    let abandoned = pull(&client, 1).await?.remove(0);
    client.close().await?;
    let (reopened, _reopened_inbox) = service
        .connect(config(&endpoint, 1000), CancellationToken::new())
        .await?;
    assert!(matches!(
        ack(&reopened, &abandoned).await,
        Err(NatsError::Invalid(_))
    ));
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let redelivery = pull(&reopened, 1).await?.remove(0);
    assert_eq!(redelivery.stream_sequence, abandoned.stream_sequence);
    assert!(redelivery.delivery_count >= 2);
    ack(&reopened, &redelivery).await?;
    service.shutdown().await?;
    closed(&reopened).await?;
    closed(&observer).await?;
    assert_eq!(
        execute(&reopened, fetch("reader", 1)).await,
        Err(NatsError::Closed)
    );
    record(
        &mut checks,
        "Close never ACKs abandoned deliveries; new session rejects stale handles; terminal application shutdown acknowledges all runtime cleanup",
    );
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
        "qualified": checks, "scope": "Owned transport, application preparation and Turso persistence, not native GUI or broker disk durability",
            "limits": {"messages_per_fetch": MAX_NATS_PULL_MESSAGES, "retained_ack_authorities": MAX_NATS_DELIVERIES},
            "automatic_ack": false, "automatic_replay": false, "application_shutdown": "acknowledged"
        }))?,
    )?;
    Ok(())
}
