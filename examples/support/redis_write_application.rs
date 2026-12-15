//! Real-peer frozen review, caller/shutdown ownership and inactive Turso authoring.
use super::*;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::{
        PayloadEncoding, ProtocolDefinition, RedisDefinition, RedisWriteCondition,
        RedisWriteDefinition, RedisWriteExpiry, RequestDefinition, SocketEncoding,
    },
    environment::{DynamicValues, TemplateContext},
    exchange::CredentialPolicy,
    redis::{RedisServices, RedisWriteService},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::sync::Arc;

#[path = "redis_resources.rs"]
mod resources;

fn context() -> TemplateContext {
    TemplateContext::capture(
        std::iter::empty::<(&str, &str)>(),
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    )
}

fn authored(endpoint: &str, key: &str, value: &str) -> RedisDefinition {
    RedisDefinition {
        endpoint: endpoint.into(),
        timeout_ms: "1500".into(),
        write: Some(RedisWriteDefinition {
            key: key.into(),
            value: value.into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn storage(root: &std::path::Path, draft: &RedisDefinition) -> Result<(), Error> {
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let folder = root.join("write-workspace");
    std::fs::create_dir(&folder)?;
    let path = folder.join("workspace.db");
    let definition = RequestDefinition::new(
        "Reviewed single-key write",
        ProtocolDefinition::Redis(draft.clone()),
    );
    let mut partial = draft.clone();
    let write = partial.write.as_mut().unwrap();
    write.key_encoding = SocketEncoding::Hex;
    write.key = "unfinished hex".into();
    write.value_encoding = PayloadEncoding::Hex;
    write.value = "?".into();
    write.expiry = RedisWriteExpiry::AfterMillis;
    write.expiry_ms = "?".into();
    let incomplete = RequestDefinition::new(
        "Incomplete write",
        ProtocolDefinition::Redis(partial.clone()),
    );
    assert!(partial.validate_for_save().is_ok());
    let storage = TursoStorageClient::create_new(&worker, &path, StorageLimits::default()).await?;
    let saved = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Write authoring".into()).await?;
        let first = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(first, None).await?;
        let second = workspace.create_definition(incomplete.clone()).await?;
        workspace.save_request(second, None).await?;
        for policy in [CredentialPolicy::Include, CredentialPolicy::Exclude] {
            let exported: serde_json::Value =
                serde_json::from_str(&workspace.export_collections(policy).await?)?;
            for expected in [&definition, &incomplete] {
                let request = exported["requests"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["definition"]["name"] == expected.name)
                    .ok_or("Missing write export")?;
                assert!(
                    serde_json::from_value::<RequestDefinition>(request["definition"].clone())?
                        == *expected
                );
            }
        }
        Ok::<_, Error>((workspace.workspace_id(), first, second))
    }
    .await;
    storage.close().await;
    let (workspace, first, second) = saved?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &path, StorageLimits::default()).await?;
    let opened = async {
        let workspace = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        assert!(workspace.opened_request(first)?.definition == definition);
        assert!(workspace.opened_request(second)?.definition == incomplete);
        let value = serde_json::to_value(&definition)?;
        assert_eq!(
            value["protocol"]["input"]["write"]
                .as_object()
                .unwrap()
                .len(),
            7
        );
        for field in ["review", "owner", "confirmed", "outcome"] {
            let mut invalid = value.clone();
            invalid["protocol"]["input"]["write"][field] = true.into();
            assert!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        }
        assert!(rustman_application::runner::request_support(&definition, None).is_err());
        Ok::<_, Error>(())
    }
    .await;
    storage.close().await;
    opened?;
    let owner = RedisWriteService::new(RedisWriteAdapter);
    assert!(owner.review(&partial, &context()).is_err());
    owner.shutdown().await?;
    Ok(())
}

pub(super) async fn qualify(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut peer, driver) = fixture(endpoint, pid).await?;
    let mut checks = Vec::new();
    let owner = RedisWriteService::new(RedisWriteAdapter);
    let mut draft = authored(endpoint, "app:write", "00ff520a");
    draft.write.as_mut().unwrap().value_encoding = PayloadEncoding::Hex;
    storage(&root, &draft).await?;
    let review = owner.review(&draft, &context())?;
    assert_eq!(review.value(), [0, 255, 82, 10]);
    assert!(!review.remaining().is_zero());
    assert_eq!(get(&mut peer, b"app:write").await?, None);
    drop(review);
    assert_eq!(get(&mut peer, b"app:write").await?, None);
    let review = owner.review(&draft, &context())?;
    let scope = review.scope();
    draft.endpoint = "redis://127.0.0.1:1/0".into();
    draft.write.as_mut().unwrap().key = "changed".into();
    draft.write.as_mut().unwrap().value = "changed".into();
    let observation = owner.commit(review, CancellationToken::new()).await?;
    assert!(observation.scope == scope);
    assert_eq!(observation.outcome, RedisWriteOutcome::Applied);
    assert_eq!(
        get(&mut peer, b"app:write").await?,
        Some(vec![0, 255, 82, 10])
    );
    assert_eq!(get(&mut peer, b"changed").await?, None);
    record(
        &mut checks,
        "Real Turso and exchange preserve valid/incomplete inactive authoring; discarded review does no I/O; commit uses frozen exact scope after edits",
    );

    let draft = authored(endpoint, "app:authority", "not admitted");
    let neighbor = RedisWriteService::new(RedisWriteAdapter);
    assert!(matches!(
        neighbor
            .commit(owner.review(&draft, &context())?, CancellationToken::new())
            .await,
        Err(RedisError::Invalid(_))
    ));
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        owner
            .commit(owner.review(&draft, &context())?, cancelled)
            .await,
        Err(RedisError::Cancelled)
    ));
    assert_eq!(get(&mut peer, b"app:authority").await?, None);
    let dormant = neighbor.review(&draft, &context())?;
    neighbor.shutdown().await?;
    assert!(neighbor.review(&draft, &context()).is_err());
    assert!(matches!(
        neighbor.commit(dormant, CancellationToken::new()).await,
        Err(RedisError::Closed)
    ));
    let review = owner.review(&draft, &context())?;
    assert_eq!(
        owner
            .commit(review, CancellationToken::new())
            .await?
            .outcome,
        RedisWriteOutcome::Applied
    );
    assert_eq!(
        owner
            .commit(owner.review(&draft, &context())?, CancellationToken::new())
            .await?
            .outcome,
        RedisWriteOutcome::ConditionNotMet
    );
    record(
        &mut checks,
        "Reviews are bound to their exact owner, consumed on admission attempts and invalid after shutdown; default NX protects existing values",
    );

    for mode in ["cancel", "drop", "shutdown"] {
        let key = format!("app:uncertain:{mode}");
        let encoded = redis::cmd("SET")
            .arg(&key)
            .arg(mode)
            .arg("KEEPTTL")
            .get_packed_command();
        let relay = publication::Relay::command(endpoint, encoded).await?;
        let services = RedisServices::new(
            RedisAdapter,
            RedisPubSubAdapter,
            rustman_network::redis::RedisPublishAdapter,
            RedisWriteAdapter,
        );
        let service = services.writes.clone();
        let reader = services
            .reads
            .connect(config(endpoint, 1500), CancellationToken::new())
            .await?;
        let (subscriber, mut inbox) = services
            .subscriptions
            .subscribe(
                config(endpoint, 1500),
                RedisSubscriptionBinding::Exact(b"app:neighbor".to_vec()),
                CancellationToken::new(),
            )
            .await?;
        let mut draft = authored(&relay.endpoint, &key, mode);
        draft.write.as_mut().unwrap().condition = RedisWriteCondition::Always;
        let review = service.review(&draft, &context())?;
        let token = CancellationToken::new();
        let cancel = token.clone();
        let caller = service.clone();
        let task = tokio::spawn(async move { caller.commit(review, token).await });
        tokio::time::timeout(DEADLINE, async {
            while get(&mut peer, key.as_bytes()).await? != Some(mode.as_bytes().to_vec()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, Error>(())
        })
        .await??;
        match mode {
            "cancel" => cancel.cancel(),
            "drop" => task.abort(),
            _ => (),
        }
        if mode == "shutdown" {
            tokio::time::timeout(DEADLINE, services.shutdown()).await??;
        } else {
            tokio::time::timeout(DEADLINE, service.shutdown()).await??;
            assert_eq!(
                reader
                    .read(RedisRead::Ping, CancellationToken::new())
                    .await?
                    .reply,
                RedisReply::Value(RedisValue::Simple("PONG".into()))
            );
            assert_eq!(
                publish(&mut peer, b"app:neighbor", b"still active").await?,
                1
            );
            assert_eq!(
                tokio::time::timeout(DEADLINE, inbox.recv())
                    .await?
                    .ok_or("Missing neighboring push")?
                    .payload,
                b"still active"
            );
            services.shutdown().await?;
        }
        assert!(matches!(*reader.state().borrow(), RedisState::Closed(_)));
        assert!(inbox.recv().await.is_none());
        subscriber.close().await?;
        if mode == "drop" {
            assert!(matches!(task.await, Err(error) if error.is_cancelled()));
        } else {
            assert_eq!(
                task.await??.outcome,
                RedisWriteOutcome::Unconfirmed(RedisWriteUnconfirmed::Cancelled)
            );
        }
        relay.close().await?;
        assert_eq!(
            get(&mut peer, key.as_bytes()).await?,
            Some(mode.as_bytes().to_vec())
        );
    }
    record(
        &mut checks,
        "Applied writes with withheld replies remain unconfirmed on cancel, caller drop and shutdown; each owner drains without replay",
    );

    let mut draft = authored(endpoint, "app:json", " { \"exact\" : true }\r\n");
    draft.write.as_mut().unwrap().value_encoding = PayloadEncoding::Json;
    let review = owner.review(&draft, &context())?;
    assert_eq!(
        review.value(),
        draft.write.as_ref().unwrap().value.as_bytes()
    );
    assert_eq!(
        owner
            .commit(review, CancellationToken::new())
            .await?
            .outcome,
        RedisWriteOutcome::Applied
    );
    draft.write.as_mut().unwrap().value = "{".into();
    assert!(owner.review(&draft, &context()).is_err());
    draft.write.as_mut().unwrap().key = "{{missing}}".into();
    assert!(owner.review(&draft, &context()).is_err());
    owner.shutdown().await?;
    owner.shutdown().await?;
    driver.close().await;
    drop(peer);
    resources::measure(endpoint, &root).await?;
    record(
        &mut checks,
        "JSON bytes remain exact; invalid and unresolved input fail before review; shutdown is acknowledged and idempotent; 24 four-owner cycles return to zero live Tokio tasks",
    );
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&json!({
            "scope":"Owned single-use Redis write review and real Turso, not native GUI acceptance",
            "checks":checks, "replay":false, "limitations":["Native controls have separate acceptance receipts", "Review expiry is not exercised by this finite run", "Trusted literal-IP plaintext only"]
        }))?,
    )?;
    Ok(())
}
