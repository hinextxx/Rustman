//! Finite Redis TLS and ACL qualification against disposable official peers.
#[path = "support/redis_legacy_endpoint.rs"]
mod redis_legacy_endpoint;

use anyhow::{ensure, Context, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{
            ProtocolDefinition, RedisCredentialRef, RedisDefinition, RedisPubSubDefinition,
            RedisPublicationDefinition, RedisSecuritySelection, RedisSubscriptionMode,
            RedisWriteDefinition, RequestDefinition,
        },
        tls::{TlsClientFiles, TlsProfile, TlsProfileRef},
        CredentialId, TlsProfileId,
    },
    environment::{DynamicValues, TemplateContext},
    exchange::{ConflictPolicy, CredentialPolicy},
    preparation::PreparationOptions,
    protocol::redis::{publication::RedisPublishOutcome, write::RedisWriteOutcome, *},
    redis::{self as policy, RedisClient, RedisServices},
    workspace_backup::{ArchiveInspection, ArchivePolicy, CaptureOptions, WorkspaceCapture},
};
use rustman_infrastructure::{
    artifact::TokioArtifactReader,
    storage::{StorageLimits, TursoStorageClient},
};
use rustman_network::redis::{
    RedisAdapter, RedisPubSubAdapter, RedisPublishAdapter, RedisWriteAdapter,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

type Cancel = CancellationToken;
const KEY: &[u8] = b"public:secure";
const CHANNEL: &str = "public:changes";

struct Fixture {
    input: RedisDefinition,
    context: TemplateContext,
    options: PreparationOptions,
    reference: RedisCredentialRef,
}

impl Fixture {
    fn new(tls: &Path, port: u16, client: bool, acl: bool) -> Self {
        let origin = format!("rediss://127.0.0.1:{port}");
        let id = TlsProfileId::new();
        let reference = RedisCredentialRef {
            id: CredentialId::new(),
            origin: origin.clone(),
        };
        let path = |name: &str| tls.join(name).to_string_lossy().into_owned();
        Self {
            input: RedisDefinition {
                endpoint: format!("{origin}/3"),
                security: Some(RedisSecuritySelection {
                    tls_profile: TlsProfileRef::Profile { id },
                    authentication: acl.then(|| reference.clone()),
                }),
                pubsub: Some(RedisPubSubDefinition {
                    channel: CHANNEL.into(),
                    ..Default::default()
                }),
                write: Some(RedisWriteDefinition {
                    key: "public:secure".into(),
                    value: "verified".into(),
                    ..Default::default()
                }),
                publication: Some(RedisPublicationDefinition {
                    channel: CHANNEL.into(),
                    payload: "event".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            context: TemplateContext::capture(
                [("origin", origin.as_str())],
                DynamicValues {
                    now: String::new(),
                    timestamp: String::new(),
                    uuid_v4: String::new(),
                    uuid_v7: String::new(),
                },
            ),
            options: PreparationOptions {
                tls_profiles: vec![TlsProfile {
                    id,
                    name: "Disposable Redis TLS".into(),
                    enabled: true,
                    origin,
                    ca_file: Some(path("ca.pem")),
                    client: client.then(|| TlsClientFiles {
                        certificate_file: path("client.pem"),
                        private_key_file: path("client.key"),
                    }),
                }],
                ..Default::default()
            },
            reference,
        }
    }

    fn authorize(&self, s: &RedisServices, password: &str, limited: bool) -> Result<()> {
        let username = if limited {
            "probe-acl-limited"
        } else {
            "probe-acl-redis"
        };
        let credentials = RedisAuthentication::UserPassword {
            username: username.to_string().into(),
            password: password.to_string().into(),
        };
        let debug = format!("{credentials:?}");
        ensure!(!debug.contains(username) && !debug.contains(password));
        s.credentials
            .set(self.reference.clone(), credentials)
            .map_err(anyhow::Error::msg)?;
        ensure!(s.credentials.available(&self.reference));
        Ok(())
    }

    async fn connect(&self, s: &RedisServices) -> Result<RedisClient> {
        s.connect_definition(&self.input, &self.context, &self.options, Cancel::new())
            .await
            .map_err(anyhow::Error::msg)
    }

    async fn denied(&self, s: &RedisServices) -> Result<()> {
        let error = self
            .connect(s)
            .await
            .err()
            .context("Unexpected secure read connection")?;
        ensure!(!error.to_string().contains("probe-acl"));
        let error = s
            .subscribe_definition(&self.input, &self.context, &self.options, Cancel::new())
            .await
            .err()
            .context("Unexpected secure subscription")?;
        ensure!(!error.contains("probe-acl"));
        Ok(())
    }
}

async fn persistence(root: &Path, case: &Fixture) -> Result<()> {
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let directory = root.join("workspace");
    std::fs::create_dir(&directory)?;
    let path = directory.join("workspace.db");
    let store = TursoStorageClient::create_new(&worker, &path, StorageLimits::default()).await?;
    let definition = RequestDefinition::new(
        "Scoped Redis",
        ProtocolDefinition::Redis(case.input.clone()),
    );
    let result = async {
        let mut ws =
            DesktopWorkspace::create(Arc::new(store.clone()), "Redis security".into()).await?;
        ws.set_tls_profiles(case.options.tls_profiles.clone())
            .await
            .context("Saving TLS profiles")?;
        let id = ws
            .create_definition(definition.clone())
            .await
            .context("Creating request")?;
        ws.save_request(id, None).await.context("Saving request")?;
        let unsaved = ws
            .create_definition(definition.clone())
            .await
            .context("Creating draft")?;
        let capture = WorkspaceCapture::capture(
            Arc::new(store.clone()),
            ws.workspace_id(),
            CaptureOptions {
                recovery: true,
                ..Default::default()
            },
            None,
        )
        .await
        .context("Capturing Redis workspace")?;
        let archive = capture
            .encode_archive(ArchivePolicy::Portable)
            .context("Encoding portable backup")?;
        ensure!(
            !archive.contains(&case.reference.id.to_string()) && !archive.contains("probe-acl")
        );
        let checked = ArchiveInspection::parse(&archive, None)
            .await
            .context("Reading portable backup")?;
        ensure!(
            checked.capture().summary().recovery_drafts == 0
                && checked.capture().summary().requests > 0
        );
        let full = capture.encode_archive(ArchivePolicy::Plaintext)?;
        ensure!(!full.contains("probe-acl") && !full.contains("PRIVATE KEY"));
        let recovered = ArchiveInspection::parse(&full, None).await?;
        ensure!(recovered.capture().summary().recovery_drafts > 0);
        for policy in [CredentialPolicy::Include, CredentialPolicy::Exclude] {
            let text = ws.export_collections(policy).await?;
            ensure!(
                !text.contains(&case.reference.id.to_string())
                    && !text.contains("client.key")
                    && !text.contains("ca.pem")
                    && !text.contains("probe-acl")
            );
            let doc: serde_json::Value = serde_json::from_str(&text)?;
            let exported: RequestDefinition =
                serde_json::from_value(doc["requests"][0]["definition"].clone())?;
            ensure!(exported.has_unavailable_credentials());
            let ProtocolDefinition::Redis(draft) = exported.protocol else {
                anyhow::bail!("Expected Redis")
            };
            let selection = draft.security.context("Missing security selection")?;
            ensure!(
                selection.tls_profile == TlsProfileRef::Unavailable
                    && selection
                        .authentication
                        .context("Missing credential reference")?
                        .id
                        != case.reference.id
            );
            let target =
                DesktopWorkspace::create(Arc::new(store.clone()), format!("Imported {policy:?}"))
                    .await?;
            let plan = target
                .preview_collection_import(&text, ConflictPolicy::Reject)
                .await?;
            target.import_collections(plan).await?;
            let projection = target.projection().await?;
            ensure!(projection.workspace.requests.len() == 1);
            ensure!(projection.workspace.requests[0]
                .saved
                .definition
                .has_unavailable_credentials());
        }
        let mut invalid = serde_json::to_value(&definition)?;
        invalid["protocol"]["input"]["security"]["password"] = "forbidden".into();
        ensure!(serde_json::from_value::<RequestDefinition>(invalid).is_err());
        Ok::<_, anyhow::Error>((ws.workspace_id(), id, unsaved))
    }
    .await;
    store.close().await;
    let (workspace, id, unsaved) = result?;
    let reopened =
        TursoStorageClient::connect_existing(&worker, &path, StorageLimits::default()).await?;
    let result = async {
        let ws = DesktopWorkspace::load(workspace, Arc::new(reopened.clone())).await?;
        ensure!(ws.opened_request(id)?.definition == definition);
        let draft = ws.opened_request(unsaved)?;
        ensure!(draft.definition == definition && draft.is_dirty && draft.saved_revision.is_none());
        ensure!(
            ws.projection()
                .await?
                .workspace
                .workspace
                .value
                .tls_profiles
                == case.options.tls_profiles
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    reopened.close().await;
    result
}

async fn ping(client: &RedisClient) -> Result<()> {
    ensure!(
        client.read(RedisRead::Ping, Cancel::new()).await?.reply
            == RedisReply::Value(RedisValue::Simple("PONG".into()))
    );
    Ok(())
}

async fn roundtrip(case: &Fixture, s: &RedisServices, limited: bool) -> Result<()> {
    let client = case.connect(s).await?;
    ping(&client).await?;
    let (sub, mut inbox) = s
        .subscribe_definition(&case.input, &case.context, &case.options, Cancel::new())
        .await
        .map_err(anyhow::Error::msg)?;
    let review = s
        .review_write(&case.input, &case.context, &case.options, Cancel::new())
        .await
        .map_err(anyhow::Error::msg)?;
    ensure!(review.matches(&case.input, &case.context));
    let write = s.writes.commit(review, Cancel::new()).await?.outcome;
    let publication = s
        .prepare_publication(&case.input, &case.context, &case.options, Cancel::new())
        .await
        .map_err(anyhow::Error::msg)?;
    let publish = s
        .publications
        .publish(publication, Cancel::new())
        .await?
        .outcome;
    if limited {
        ensure!(matches!(write, RedisWriteOutcome::Rejected));
        ensure!(matches!(publish, RedisPublishOutcome::Rejected));
        let reply = client
            .read(
                RedisRead::Get {
                    key: b"private:denied".to_vec(),
                },
                Cancel::new(),
            )
            .await?
            .reply;
        ensure!(
            matches!(reply, RedisReply::ServerError { code, detail } if code == "NOPERM" && detail.is_empty())
        );
        ping(&client).await?;
    } else {
        ensure!(matches!(write, RedisWriteOutcome::Applied));
        ensure!(matches!(
            publish,
            RedisPublishOutcome::Confirmed { receivers: 1 }
        ));
        let push = timeout(Duration::from_secs(3), inbox.recv())
            .await?
            .context("No push")?;
        ensure!(
            sub.accepts(&push) && push.payload == b"event" && push.channel == CHANNEL.as_bytes()
        );
        let reply = client
            .read(RedisRead::Get { key: KEY.to_vec() }, Cancel::new())
            .await?
            .reply;
        ensure!(reply == RedisReply::Value(RedisValue::Bytes(b"verified".to_vec())));
        for request in [
            RedisRead::Ttl { key: KEY.to_vec() },
            RedisRead::Strlen { key: KEY.to_vec() },
            RedisRead::Type { key: KEY.to_vec() },
            RedisRead::Scan {
                cursor: 0,
                pattern: b"public:*".to_vec(),
                count: 10,
            },
        ] {
            ensure!(!matches!(
                client.read(request, Cancel::new()).await?.reply,
                RedisReply::ServerError { .. }
            ));
        }
    }
    sub.unsubscribe(Cancel::new()).await?;
    client.close().await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().context("Missing root")?);
    let tls = PathBuf::from(args.next().context("Missing certificates")?);
    ensure!(root.starts_with(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?) && tls.starts_with(&root));
    let mut port = || -> Result<u16> { Ok(args.next().context("Missing peer")?.parse()?) };
    let mut case = Fixture::new(&tls, port()?, false, true);
    let mut mtls = Fixture::new(&tls, port()?, false, true);
    let wrong = Fixture::new(&tls, port()?, false, true);
    let anonymous = Fixture::new(&tls, port()?, false, false);
    let mut password = String::new();
    std::io::stdin().take(128).read_to_string(&mut password)?;
    ensure!(password.len() == 48);
    let s = RedisServices::with_artifacts(
        RedisAdapter,
        RedisPubSubAdapter,
        RedisPublishAdapter,
        RedisWriteAdapter,
        TokioArtifactReader,
    );
    ensure!(policy::prepare_connection(&case.input, &case.context).is_err());
    case.denied(&s).await?;
    case.authorize(&s, "deliberately-invalid", false)?;
    case.denied(&s).await?;
    case.authorize(&s, &password, false)?;
    wrong.authorize(&s, &password, false)?;
    wrong.denied(&s).await?;
    case.options.tls_profiles[0].ca_file = Some(tls.join("other-ca.pem").display().to_string());
    case.denied(&s).await?;
    case.options.tls_profiles[0].ca_file = Some(tls.join("ca.pem").display().to_string());
    for endpoint in [
        format!("{}/3", case.reference.origin.replace("rediss:", "redis:")),
        format!(
            "{}/0",
            case.reference.origin.replace("://", "://user:pass@")
        ),
        format!("{}/0", wrong.reference.origin),
        format!("{}/16", case.reference.origin),
    ] {
        case.input.endpoint = endpoint;
        ensure!(policy::prepare_connection(&case.input, &case.context).is_err());
        case.denied(&s).await?;
    }
    case.input.endpoint = "{{origin}}/3".into();
    let original = std::mem::replace(
        &mut case.context,
        TemplateContext::capture(
            [("origin", wrong.reference.origin.as_str())],
            DynamicValues {
                now: String::new(),
                timestamp: String::new(),
                uuid_v4: String::new(),
                uuid_v7: String::new(),
            },
        ),
    );
    ensure!(policy::connection_endpoint(&case.input, &case.context).is_err());
    case.denied(&s).await?;
    case.context = original;
    println!("Rejected missing credentials, failed AUTH, wrong CA and identity, invalid scopes and downgrade");
    let client = anonymous.connect(&s).await?;
    ping(&client).await?;
    client.close().await?;
    mtls.authorize(&s, &password, false)?;
    mtls.denied(&s).await?;
    mtls.options.tls_profiles[0].client = Some(TlsClientFiles {
        certificate_file: tls.join("client.pem").display().to_string(),
        private_key_file: tls.join("client.key").display().to_string(),
    });
    mtls.input.pubsub = Some(RedisPubSubDefinition {
        mode: RedisSubscriptionMode::Pattern,
        channel: "public:*".into(),
        ..Default::default()
    });
    roundtrip(&mtls, &s, false).await?;
    roundtrip(&case, &s, false).await?;
    case.authorize(&s, &password, true)?;
    roundtrip(&case, &s, true).await?;
    let mut forbidden = case.input.clone();
    forbidden
        .pubsub
        .as_mut()
        .context("Missing channel")?
        .channel = "private:denied".into();
    let denial = timeout(
        Duration::from_secs(3),
        s.subscribe_definition(&forbidden, &case.context, &case.options, Cancel::new()),
    )
    .await?
    .err()
    .context("Unexpected ACL grant on a restricted channel")?;
    ensure!(!denial.contains("probe-acl") && !denial.contains("private:denied"));
    println!("Verified TLS, mutual TLS, anonymous TLS, ACL, six typed reads, subscriptions, SET and PUBLISH");
    let read = case.connect(&s).await?;
    let (subscription, mut inbox) = s
        .subscribe_definition(&case.input, &case.context, &case.options, Cancel::new())
        .await
        .map_err(anyhow::Error::msg)?;
    let review = s
        .review_write(&case.input, &case.context, &case.options, Cancel::new())
        .await
        .map_err(anyhow::Error::msg)?;
    let publication = s
        .prepare_publication(&case.input, &case.context, &case.options, Cancel::new())
        .await
        .map_err(anyhow::Error::msg)?;
    case.authorize(&s, &password, false)?;
    ensure!(!review.matches(&case.input, &case.context));
    ensure!(s.writes.commit(review, Cancel::new()).await.is_err());
    ensure!(s
        .publications
        .publish(publication, Cancel::new())
        .await
        .is_err());
    for mut state in [read.state(), subscription.state()] {
        timeout(
            Duration::from_secs(3),
            state.wait_for(|v| matches!(v, RedisState::Closed(_))),
        )
        .await??;
    }
    ensure!(timeout(Duration::from_secs(3), inbox.recv())
        .await?
        .is_none());
    println!("Replacing the credential closed live clients and invalidated prepared operations");
    persistence(&root, &case).await?;
    redis_legacy_endpoint::qualify(&root).await?;
    s.credentials
        .clear(case.reference.id)
        .map_err(anyhow::Error::msg)?;
    case.denied(&s).await?;
    s.credentials.clear_all().map_err(anyhow::Error::msg)?;
    mtls.denied(&s).await?;
    s.shutdown().await?;
    println!("Clearing references, save/reopen, export redaction and terminal shutdown passed");
    Ok(())
}
