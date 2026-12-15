//! Real Turso round trips for inactive PubSub authoring.
use super::*;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::{
        PayloadEncoding, ProtocolDefinition, RedisDefinition, RedisPubSubDefinition,
        RedisPublicationDefinition, RedisSubscriptionMode, RequestDefinition, SocketEncoding,
    },
    environment::{DynamicValues, TemplateContext},
    exchange::CredentialPolicy,
    redis::{prepare_connection, prepare_publication, prepare_read, prepare_subscription},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::sync::Arc;

pub(super) async fn qualify(
    root: &std::path::Path,
    endpoint: &str,
) -> Result<(RedisDefinition, TemplateContext), Error> {
    let context = TemplateContext::capture(
        [
            ("endpoint", endpoint),
            ("channel", "6170703a70756273756200ff"),
            ("pattern", "app:draft:*"),
            ("payload", "00 FF 0D 0A"),
        ],
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    );
    let draft = RedisDefinition {
        endpoint: "{{endpoint}}".into(),
        timeout_ms: "1500".into(),
        pubsub: Some(RedisPubSubDefinition {
            mode: RedisSubscriptionMode::Exact,
            channel: "{{channel}}".into(),
            encoding: SocketEncoding::Hex,
        }),
        publication: Some(RedisPublicationDefinition {
            channel: "{{channel}}".into(),
            channel_encoding: SocketEncoding::Hex,
            payload: "{{payload}}".into(),
            payload_encoding: PayloadEncoding::Hex,
        }),
        ..Default::default()
    };
    let definition = RequestDefinition::new(
        "Explicit Redis subscription",
        ProtocolDefinition::Redis(draft.clone()),
    );
    let mut unfinished = draft.clone();
    unfinished.pubsub.as_mut().unwrap().channel = "0ff?".into();
    unfinished.publication.as_mut().unwrap().payload = "unfinished hex".into();
    unfinished.timeout_ms = "15?".into();
    let incomplete = RequestDefinition::new(
        "Incomplete subscription",
        ProtocolDefinition::Redis(unfinished.clone()),
    );
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let folder = root.join("subscription-workspace");
    std::fs::create_dir(&folder)?;
    let path = folder.join("workspace.db");
    let storage = TursoStorageClient::create_new(&worker, &path, StorageLimits::default()).await?;
    let saved = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "PubSub authoring".into()).await?;
        let id = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(id, None).await?;
        let incomplete_id = workspace.create_definition(incomplete.clone()).await?;
        workspace.save_request(incomplete_id, None).await?;
        for policy in [CredentialPolicy::Exclude, CredentialPolicy::Include] {
            let exported: serde_json::Value =
                serde_json::from_str(&workspace.export_collections(policy).await?)?;
            let requests = exported["requests"]
                .as_array()
                .ok_or("Missing exported requests")?;
            assert_eq!(requests.len(), 2);
            for expected in [&definition, &incomplete] {
                let value = requests
                    .iter()
                    .find(|request| request["definition"]["name"] == expected.name)
                    .ok_or("Missing exported definition")?;
                let actual: RequestDefinition =
                    serde_json::from_value(value["definition"].clone())?;
                assert!(actual == *expected);
            }
        }
        Ok::<_, Error>((workspace.workspace_id(), id, incomplete_id))
    }
    .await;
    storage.close().await;
    let (workspace, id, incomplete_id) = saved?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &path, StorageLimits::default()).await?;
    let opened = async {
        let workspace = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        let reopened = workspace.opened_request(id)?;
        assert!(reopened.definition == definition && !reopened.is_dirty);
        assert!(workspace.opened_request(incomplete_id)?.definition == incomplete);
        let value = serde_json::to_value(&reopened.definition)?;
        assert_eq!(
            value["protocol"]["input"]["pubsub"]
                .as_object()
                .unwrap()
                .len(),
            3
        );
        for field in ["session_id", "connected", "messages"] {
            let mut invalid = value.clone();
            invalid["protocol"]["input"]["pubsub"][field] = 1.into();
            assert!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        }
        assert_eq!(
            value["protocol"]["input"]["publication"]
                .as_object()
                .unwrap()
                .len(),
            4
        );
        for field in ["receivers", "outcome", "elapsed"] {
            let mut invalid = value.clone();
            invalid["protocol"]["input"]["publication"][field] = 1.into();
            assert!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        }
        assert!(rustman_application::runner::request_support(&definition, None).is_err());
        Ok::<_, Error>(())
    }
    .await;
    storage.close().await;
    opened?;
    assert!(unfinished.validate_for_save().is_ok());
    assert!(prepare_subscription(&unfinished, &context).is_err());
    assert!(prepare_connection(&unfinished, &context).is_err());
    assert!(prepare_publication(&unfinished, &context).is_err());
    let scope = prepare_publication(&draft, &context)?.scope();
    assert_eq!(scope.endpoint, endpoint);
    assert_eq!(scope.channel, b"app:pubsub\0\xff");
    assert_eq!(scope.payload_bytes, 4);
    assert!(matches!(
        prepare_read(&unfinished, &context)?,
        RedisRead::Ping
    ));
    assert_eq!(
        prepare_subscription(&draft, &context)?,
        RedisSubscriptionBinding::Exact(b"app:pubsub\0\xff".to_vec())
    );
    let mut changed = draft.clone();
    changed.pubsub.as_mut().unwrap().channel = "{{missing}}".into();
    assert!(prepare_subscription(&changed, &context).is_err());
    changed.pubsub.as_mut().unwrap().channel = "00 ".repeat(MAX_REDIS_KEY + 1);
    assert!(changed.validate_for_save().is_ok());
    assert!(prepare_subscription(&changed, &context).is_err());
    changed.pubsub = Some(RedisPubSubDefinition {
        mode: RedisSubscriptionMode::Pattern,
        channel: "{{pattern}}".into(),
        encoding: SocketEncoding::Text,
    });
    assert_eq!(
        prepare_subscription(&changed, &context)?,
        RedisSubscriptionBinding::Pattern(b"app:draft:*".to_vec())
    );
    changed.pubsub = None;
    changed.publication = None;
    assert!(prepare_subscription(&changed, &context).is_err());
    assert_eq!(
        serde_json::to_value(&changed)?.as_object().unwrap().len(),
        8
    );
    Ok((draft, context))
}
