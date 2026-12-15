//! Finite application credential/lifecycle exercise against official loopback peers.
use std::{path::Path, time::Duration};

use anyhow::{ensure, Result};
use rustman_application::{
    domain::{
        request::{
            NatsAuthenticationKind, NatsCredentialRef, NatsDefinition, NatsSecuritySelection,
        },
        tls::{TlsClientFiles, TlsProfile, TlsProfileRef},
        CredentialId, TlsProfileId,
    },
    environment::{DynamicValues, TemplateContext},
    nats::{
        prepare_secure_connection, NatsClient, NatsCredentials, NatsInbox, NatsService,
        PreparedNatsConnection,
    },
    preparation::{Artifact, ArtifactError, ArtifactReader, PreparationOptions},
    protocol::nats::*,
};
use rustman_infrastructure::artifact::TokioArtifactReader;
use rustman_network::nats::NatsAdapter;
use tokio_util::sync::CancellationToken;

struct Input {
    definition: NatsDefinition,
    selection: NatsSecuritySelection,
    options: PreparationOptions,
    context: TemplateContext,
}

async fn persistence(root: &Path, input: &Input) -> Result<()> {
    use rustman_application::{
        desktop_workspace::DesktopWorkspace,
        domain::request::{ProtocolDefinition, RequestDefinition},
        exchange::{ConflictPolicy, CredentialPolicy},
    };
    use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
    use std::sync::Arc;
    let worker =
        std::path::PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let directory = root.join("security-storage");
    std::fs::create_dir(&directory)?;
    let path = directory.join("security-workspace.db");
    let storage = TursoStorageClient::create_new(&worker, &path, StorageLimits::default()).await?;
    let definition = RequestDefinition::new(
        "Scoped secure NATS",
        ProtocolDefinition::Nats(NatsDefinition {
            security: Some(input.selection.clone()),
            ..input.definition.clone()
        }),
    );
    let result = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "NATS security".into()).await?;
        workspace
            .set_tls_profiles(input.options.tls_profiles.clone())
            .await?;
        let request = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(request, None).await?;
        for policy in [CredentialPolicy::Include, CredentialPolicy::Exclude] {
            let content = workspace.export_collections(policy).await?;
            for marker in [
                "disposable-password",
                "rustman-disposable-token",
                "PRIVATE KEY",
                "ca.pem",
                &input.reference().id.to_string(),
            ] {
                ensure!(!content.contains(marker));
            }
            let document: serde_json::Value = serde_json::from_str(&content)?;
            let exported: RequestDefinition =
                serde_json::from_value(document["requests"][0]["definition"].clone())?;
            ensure!(exported.has_unavailable_credentials());
            let ProtocolDefinition::Nats(exported) = &exported.protocol else {
                anyhow::bail!("Not NATS")
            };
            let security = exported.security.as_ref().unwrap();
            ensure!(
                security.tls_profile == TlsProfileRef::Unavailable
                    && security.authentication.as_ref().unwrap().id != input.reference().id
            );
            let target =
                DesktopWorkspace::create(Arc::new(storage.clone()), format!("Imported {policy:?}"))
                    .await?;
            let plan = target
                .preview_collection_import(&content, ConflictPolicy::Reject)
                .await?;
            target.import_collections(plan).await?;
            let projection = target.projection().await?;
            ensure!(projection.workspace.requests.len() == 1);
            ensure!(projection.workspace.requests[0]
                .saved
                .definition
                .has_unavailable_credentials());
        }
        let mut malformed = serde_json::to_value(&definition)?;
        malformed["protocol"]["input"]["security"]["token"] = "not allowed".into();
        ensure!(serde_json::from_value::<RequestDefinition>(malformed).is_err());
        Ok::<_, anyhow::Error>((workspace.workspace_id(), request))
    }
    .await;
    storage.close().await;
    let (workspace, request) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &path, StorageLimits::default()).await?;
    let result = async {
        let reopened = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        ensure!(reopened.opened_request(request)?.definition == definition);
        let projection = reopened.projection().await?;
        ensure!(projection.workspace.workspace.value.tls_profiles == input.options.tls_profiles);
        let ProtocolDefinition::Nats(saved) =
            &reopened.opened_request(request)?.definition.protocol
        else {
            anyhow::bail!("Not NATS")
        };
        let service = NatsService::with_artifacts(NatsAdapter, TokioArtifactReader);
        ensure!(service
            .connect_definition(
                saved,
                &input.context,
                &input.options,
                CancellationToken::new()
            )
            .await
            .is_err());
        ensure!(rustman_application::nats::prepare_connection(saved, &input.context).is_err());
        service
            .credentials()
            .set(input.reference(), token())
            .map_err(anyhow::Error::msg)?;
        let (client, mut inbox) = service
            .connect_definition(
                saved,
                &input.context,
                &input.options,
                CancellationToken::new(),
            )
            .await
            .map_err(anyhow::Error::msg)?;
        roundtrip(&client, &mut inbox).await?;
        service.shutdown().await?;
        closed(&client).await?;
        ensure!(!service.credentials().available(&input.reference()));
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result
}

impl Input {
    fn new(
        root: &Path,
        endpoint: &str,
        kind: Option<NatsAuthenticationKind>,
        identity: bool,
    ) -> Self {
        let id = TlsProfileId::new();
        let path = |name: &str| root.join("tls").join(name).to_string_lossy().into_owned();
        Self {
            definition: NatsDefinition {
                endpoint: "{{endpoint}}".into(),
                ..NatsDefinition::default()
            },
            selection: NatsSecuritySelection {
                tls_profile: TlsProfileRef::Profile { id },
                authentication: kind.map(|kind| NatsCredentialRef {
                    id: CredentialId::new(),
                    kind,
                    origin: endpoint.into(),
                }),
            },
            options: PreparationOptions {
                tls_profiles: vec![TlsProfile {
                    id,
                    name: "Disposable NATS TLS".into(),
                    enabled: true,
                    origin: endpoint.into(),
                    ca_file: Some(path("ca.pem")),
                    client: identity.then(|| TlsClientFiles {
                        certificate_file: path("client.pem"),
                        private_key_file: path("client-key.pem"),
                    }),
                }],
                ..PreparationOptions::default()
            },
            context: TemplateContext::capture(
                [("endpoint", endpoint)],
                DynamicValues {
                    now: String::new(),
                    timestamp: String::new(),
                    uuid_v4: String::new(),
                    uuid_v7: String::new(),
                },
            ),
        }
    }
    async fn prepare(
        &self,
        credentials: &NatsCredentials,
    ) -> Result<PreparedNatsConnection, String> {
        prepare_secure_connection(
            &NatsDefinition {
                security: Some(self.selection.clone()),
                ..self.definition.clone()
            },
            credentials,
            &self.context,
            &self.options,
            &TokioArtifactReader,
        )
        .await
    }
    fn reference(&self) -> NatsCredentialRef {
        self.selection
            .authentication
            .clone()
            .expect("Authenticated fixture")
    }
}

fn token() -> NatsAuthentication {
    NatsAuthentication::Token("rustman-disposable-token".to_string().into())
}

fn publish() -> NatsCommand {
    NatsCommand::Publish {
        subject: "rustman.app.secure".into(),
        reply: None,
        headers: vec![],
        payload: vec![0, 255, 65, 10],
    }
}
async fn closed(client: &NatsClient) -> Result<()> {
    let mut state = client.state();
    tokio::time::timeout(
        Duration::from_secs(4),
        state.wait_for(|value| matches!(value, NatsState::Closed(_))),
    )
    .await??;
    Ok(())
}
async fn roundtrip(client: &NatsClient, inbox: &mut NatsInbox) -> Result<()> {
    client
        .execute(
            NatsCommand::Subscribe {
                id: "secure".into(),
                subject: "rustman.app.secure".into(),
                queue_group: None,
            },
            CancellationToken::new(),
        )
        .await?;
    ensure!(client.execute(publish(), CancellationToken::new()).await? == NatsOutcome::Published);
    let message = tokio::time::timeout(Duration::from_secs(3), inbox.recv())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Missing authenticated message"))?;
    ensure!(message.payload == [0, 255, 65, 10] && client.accepts(&message));
    Ok(())
}

struct HeldReader {
    entered: tokio::sync::Semaphore,
    resume: tokio::sync::Semaphore,
}
#[async_trait::async_trait]
impl ArtifactReader for HeldReader {
    async fn read(&self, path: &str, max: u64) -> Result<Artifact, ArtifactError> {
        self.entered.add_permits(1);
        let _permit = self
            .resume
            .acquire()
            .await
            .map_err(|_| ArtifactError::Unavailable)?;
        TokioArtifactReader.read(path, max).await
    }
}

async fn workflows(
    root: &Path,
    peers: &serde_json::Value,
    service: &NatsService,
) -> Result<Vec<&'static str>> {
    let endpoint = |label: &str| -> Result<String> {
        let raw = peers[label]["endpoint"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing owned peer"))?;
        let address: std::net::SocketAddr = raw
            .strip_prefix("tls://")
            .ok_or_else(|| anyhow::anyhow!("TLS fixture required"))?
            .parse()?;
        ensure!(address.ip() == std::net::Ipv4Addr::LOCALHOST && address.port() != 0);
        Ok(format!("tls://{address}"))
    };
    let mut checks = Vec::new();
    let raw = NatsConfig {
        endpoint: endpoint("token")?,
        timeout_ms: 2000,
        security: Some(NatsSecurity {
            tls: rustman_application::protocol::TlsClientConfig {
                origin: endpoint("token")?,
                ca_pem: Some(std::fs::read(root.join("tls/ca.pem"))?),
                client_certificate_pem: None,
                client_key_pem: None,
            },
            authentication: token(),
        }),
    };
    ensure!(matches!(
        service.connect(raw, CancellationToken::new()).await,
        Err(NatsError::Invalid(
            "Secure NATS connections require scoped application preparation"
        ))
    ));
    checks.push("Raw security material cannot bypass application credential preparation");
    for (peer, kind, value, identity) in [
        ("anonymous", None, NatsAuthentication::None, false),
        ("token", Some(NatsAuthenticationKind::Token), token(), false),
        (
            "user",
            Some(NatsAuthenticationKind::UserPassword),
            NatsAuthentication::UserPassword {
                username: "rustman".to_string().into(),
                password: "disposable-password".to_string().into(),
            },
            false,
        ),
        (
            "mtls",
            Some(NatsAuthenticationKind::UserPassword),
            NatsAuthentication::UserPassword {
                username: "rustman".to_string().into(),
                password: "disposable-password".to_string().into(),
            },
            true,
        ),
        (
            "nkey",
            Some(NatsAuthenticationKind::NKey),
            NatsAuthentication::NKey(std::fs::read_to_string(root.join("user-seed"))?.into()),
            false,
        ),
    ] {
        let input = Input::new(root, &endpoint(peer)?, kind, identity);
        let credentials = NatsCredentials::default();
        if let Some(reference) = &input.selection.authentication {
            credentials
                .set(reference.clone(), value)
                .map_err(anyhow::Error::msg)?;
        }
        let prepared = input
            .prepare(&credentials)
            .await
            .map_err(anyhow::Error::msg)?;
        ensure!(!format!("{prepared:?}").contains("disposable"));
        let (client, mut inbox) = service
            .connect_prepared(prepared, CancellationToken::new())
            .await?;
        roundtrip(&client, &mut inbox).await?;
        client.close().await?;
        closed(&client).await?;
    }
    checks.push("Scoped profile resolution and session-only token/password/NKey plus anonymous and mutual TLS exchange exact bytes");

    let mut input = Input::new(
        root,
        &endpoint("token")?,
        Some(NatsAuthenticationKind::Token),
        false,
    );
    let credentials = NatsCredentials::default();
    ensure!(input.prepare(&credentials).await.is_err());
    persistence(root, &input).await?;
    checks.push("Native Turso security references survive restart; exchange/import strip authority; explicit credential re-entry connects and shutdown clears the session");
    credentials
        .set(input.reference(), token())
        .map_err(anyhow::Error::msg)?;
    let saved = serde_json::to_string(&input.selection)?;
    for marker in ["disposable", "password", "seed", "BEGIN", "/Volumes/"] {
        ensure!(!saved.contains(marker));
    }
    let restored: NatsSecuritySelection = serde_json::from_str(&saved)?;
    ensure!(restored == input.selection);
    let mut foreign = serde_json::to_value(&restored)?;
    foreign["token"] = "not-allowed".into();
    ensure!(serde_json::from_value::<NatsSecuritySelection>(foreign).is_err());
    ensure!(input.prepare(&NatsCredentials::default()).await.is_err());
    let mut invalidated = restored.clone();
    invalidated.invalidate_local_references();
    ensure!(
        invalidated.tls_profile == TlsProfileRef::Unavailable
            && invalidated.authentication.as_ref().unwrap().id != input.reference().id
    );
    checks.push("Serialized selection carries only local references; empty sessions and foreign credential fields are rejected");

    let original = input.selection.clone();
    input.selection.authentication.as_mut().unwrap().kind = NatsAuthenticationKind::NKey;
    ensure!(input.prepare(&credentials).await.is_err());
    input.selection = original.clone();
    input.selection.authentication.as_mut().unwrap().origin = "tls://127.0.0.2:4222".into();
    ensure!(input.prepare(&credentials).await.is_err());
    input.selection = original.clone();
    input.options.tls_profiles[0].enabled = false;
    ensure!(input.prepare(&credentials).await.is_err());
    input.options.tls_profiles[0].enabled = true;
    input.selection.tls_profile = TlsProfileRef::Unavailable;
    ensure!(input.prepare(&credentials).await.is_err());
    input.selection = original;
    checks.push(
        "Wrong credential origin or method and disabled/unavailable TLS profiles cannot fall back",
    );

    let prepared = input
        .prepare(&credentials)
        .await
        .map_err(anyhow::Error::msg)?;
    credentials
        .clear(input.reference().id)
        .map_err(anyhow::Error::msg)?;
    ensure!(matches!(
        service
            .connect_prepared(prepared, CancellationToken::new())
            .await,
        Err(NatsError::Authentication)
    ));
    credentials
        .set(input.reference(), token())
        .map_err(anyhow::Error::msg)?;
    let held = HeldReader {
        entered: tokio::sync::Semaphore::new(0),
        resume: tokio::sync::Semaphore::new(0),
    };
    let secured = NatsDefinition {
        security: Some(input.selection.clone()),
        ..input.definition.clone()
    };
    let (prepared, revoked) = tokio::join!(
        prepare_secure_connection(
            &secured,
            &credentials,
            &input.context,
            &input.options,
            &held
        ),
        async {
            let _permit = held.entered.acquire().await?;
            credentials
                .clear(input.reference().id)
                .map_err(anyhow::Error::msg)?;
            held.resume.add_permits(1);
            Ok::<_, anyhow::Error>(())
        }
    );
    revoked?;
    ensure!(prepared.is_err());
    checks.push(
        "Revocation before connect and during awaited certificate IO invalidates prepared material",
    );

    for action in ["replace", "clear", "clear_all", "drop"] {
        let credentials = NatsCredentials::default();
        credentials
            .set(input.reference(), token())
            .map_err(anyhow::Error::msg)?;
        let (client, mut inbox) = service
            .connect_prepared(
                input
                    .prepare(&credentials)
                    .await
                    .map_err(anyhow::Error::msg)?,
                CancellationToken::new(),
            )
            .await?;
        roundtrip(&client, &mut inbox).await?;
        match action {
            "replace" => credentials
                .set(input.reference(), token())
                .map_err(anyhow::Error::msg)?,
            "clear" => credentials
                .clear(input.reference().id)
                .map_err(anyhow::Error::msg)?,
            "clear_all" => credentials.clear_all().map_err(anyhow::Error::msg)?,
            _ => drop(credentials),
        }
        ensure!(matches!(
            client.execute(publish(), CancellationToken::new()).await,
            Err(NatsError::Authentication)
        ));
        closed(&client).await?;
    }
    checks.push("Replace, clear, clear-all and final credential-owner Drop revoke retained live clients without replay");

    let bounded = NatsCredentials::default();
    for _ in 0..128 {
        let mut reference = input.reference();
        reference.id = CredentialId::new();
        bounded
            .set(reference, token())
            .map_err(anyhow::Error::msg)?;
    }
    ensure!(bounded.set(input.reference(), token()).is_err());
    bounded.clear_all().map_err(anyhow::Error::msg)?;
    bounded
        .set(input.reference(), token())
        .map_err(anyhow::Error::msg)?;
    checks.push("Credential session capacity is bounded and explicit clearing restores admission");

    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let mut input = Input::new(
        root,
        &format!("tls://{}", silent.local_addr()?),
        Some(NatsAuthenticationKind::Token),
        false,
    );
    input.definition.timeout_ms = 30_000;
    let credentials = NatsCredentials::default();
    credentials
        .set(input.reference(), token())
        .map_err(anyhow::Error::msg)?;
    let prepared = input
        .prepare(&credentials)
        .await
        .map_err(anyhow::Error::msg)?;
    let owner = service.clone();
    let call = tokio::spawn(async move {
        owner
            .connect_prepared(prepared, CancellationToken::new())
            .await
    });
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), silent.accept()).await??;
    credentials.clear_all().map_err(anyhow::Error::msg)?;
    ensure!(call.await?.is_err());
    use tokio::io::AsyncReadExt;
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut bytes)).await??;
    ensure!(bytes.is_empty());
    drop(socket);
    drop(silent);
    checks.push("Credential revocation cancels an admitted silent handshake and acknowledges socket cleanup");
    Ok(checks)
}

#[tokio::main]
async fn main() -> Result<()> {
    let root = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("Missing fixture root"))?;
    let root = Path::new(&root).canonicalize()?;
    ensure!(root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?));
    let peers = serde_json::from_slice(&std::fs::read(root.join("peers.json"))?)?;
    let service = NatsService::new(NatsAdapter);
    let result =
        tokio::time::timeout(Duration::from_secs(45), workflows(&root, &peers, &service)).await;
    service.shutdown().await?;
    let checks = result??;
    std::fs::write(
        root.join("wire.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "status":"passed", "checks":checks, "shutdown":"acknowledged",
            "scope":"Scoped application credentials, real Turso references and exchange invalidation; not native GUI acceptance"
        }))?,
    )?;
    Ok(())
}
