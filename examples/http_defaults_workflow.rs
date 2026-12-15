//! Real Turso, script worker and HTTP loopback acceptance; no unit cases.
use anyhow::{Context, Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        ExecutionId,
        authentication::{ApiKeyAuth, SessionAuthorization},
        catalog::Member,
        request::*,
    },
    environment::{DynamicValues, TemplateContext},
    exchange::{CollectionExportScope, ConflictPolicy, CredentialPolicy},
    http_defaults::*,
    http_execution::{
        HttpExecutionRequest, HttpOutcome, HttpTransport, HttpTransportSession,
        execute_http_request_with_defaults,
    },
    preparation::PreparationOptions,
    workspace_backup::{ArchiveInspection, ArchivePolicy, CaptureOptions},
};
use rustman_infrastructure::{
    artifact::TokioArtifactReader,
    script::ScriptWorkerClient,
    storage::{StorageLimits, TursoStorageClient},
};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use rustman_runner_host::CookieHttpTransport;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

struct ObservedTransport {
    opens: AtomicUsize,
    inner: CookieHttpTransport,
}
impl HttpTransport for ObservedTransport {
    fn open(&self) -> HttpTransportSession {
        self.opens.fetch_add(1, Ordering::SeqCst);
        self.inner.open()
    }
}
fn dynamic() -> DynamicValues {
    DynamicValues {
        now: String::new(),
        timestamp: String::new(),
        uuid_v4: String::new(),
        uuid_v7: String::new(),
    }
}
fn context() -> TemplateContext {
    TemplateContext::capture([], dynamic())
}
fn header(key: &str, value: &str, enabled: bool) -> InputRow {
    InputRow {
        key: key.into(),
        value: value.into(),
        enabled,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("http-defaults-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug");
    let worker = target.join("rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let (sent, mut received) = tokio::sync::mpsc::channel(1);
        let server = LocalHttpServer::spawn(1, move |_, request| {
            sent.try_send(request.to_vec()).expect("one bounded request");
            LocalHttpResponse::json("{\"accepted\":true}")
        }).await;
        let origin = server.url("/").trim_end_matches('/').to_string();
        let mut workspace = DesktopWorkspace::create(Arc::new(storage.clone()), "HTTP defaults acceptance".into()).await?;
        let parent = workspace.create_collection(None, "Parent".into()).await?.value.id;
        let child = workspace.create_collection(Some(parent), "Child".into()).await?.value.id;
        let definition = RequestDefinition::new("Inherited HTTP", ProtocolDefinition::Http(HttpDefinition {
            url: server.url("/original"), headers: vec![header("x-layer", "request", true), header("x-drop", "", false)],
            scripts: Scripts { before: Some("request.url += '/checked';".into()), after: None }, ..Default::default()
        }));
        let request = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(request, Some(child)).await?;
        let api_key = ApiKeyAuth::default();
        let repository = workspace.http_defaults();
        let mut stored = repository.load().await?;
        stored.configuration.collections.insert(parent, CollectionHttpDefaults { origin: origin.clone(),
            headers: vec![header("x-root", "root-value", true), header("x-layer", "parent", true), header("x-drop", "drop", true)],
            authentication: Some(SessionAuthorization::ApiKey(api_key.clone())) });
        stored.configuration.collections.insert(child, CollectionHttpDefaults { origin: origin.clone(), headers: vec![header("x-layer", "child", true)], authentication: None });
        stored.configuration.requests.insert(request, RequestHttpDefaults { headers: DefaultsMode::Inherit, authentication: DefaultsMode::Inherit });
        let stale = stored.clone();
        let stored = repository.save(&stored).await?;
        ensure!(matches!(repository.save(&stale).await, Err(StorageError::Conflict)));
        let mut wrong_owner = stored.clone();
        wrong_owner.configuration.requests.insert(rustman_application::domain::RequestId::new(), RequestHttpDefaults::default());
        ensure!(repository.save(&wrong_owner).await.is_err());
        let duplicate_json = format!("{{\"collections\":{{}},\"requests\":{{\"{request}\":{{\"headers\":\"inherit\",\"authentication\":\"inherit\"}},\"{request}\":{{\"headers\":\"override\",\"authentication\":\"override\"}}}}}}");
        ensure!(serde_json::from_str::<HttpDefaultsDocument>(&duplicate_json).is_err());
        let plan = workspace.http_defaults_plan(request).await?;
        ensure!(plan.parent == Some(child), "saved location must come from catalog, not editor-only projection");
        let (resolved, sources) = plan.apply(&definition, context())?;
        let ProtocolDefinition::Http(http) = &resolved.protocol else { unreachable!() };
        ensure!(!http.policy.follow_redirects);
        ensure!(http.headers.iter().any(|h| h.key == "x-root" && h.value == "root-value"));
        ensure!(http.headers.iter().any(|h| h.key == "x-layer" && h.value == "request"));
        ensure!(!http.headers.iter().any(|h| h.key == "x-drop"));
        ensure!(sources.authentication == Some(parent) && sources.headers["x-root"] == Some(parent));
        ensure!(stored.configuration.require_standalone(request).is_err());

        let options = PreparationOptions::default();
        options.authentication.set_api_key(api_key, "fixture-session-key".into()).map_err(anyhow::Error::msg)?;
        let transport = ObservedTransport { opens: AtomicUsize::new(0), inner: CookieHttpTransport(Default::default()) };
        let execute = |definition| HttpExecutionRequest { request_id: request, execution_id: ExecutionId::new(), definition,
            environment: None, dynamic: dynamic(), script_executor: Arc::new(ScriptWorkerClient::new(target.join("rustman-script-worker"))),
            preparation_options: options.clone(), cancellation: CancellationToken::new() };
        let completion = execute_http_request_with_defaults(execute(definition.clone()), &TokioArtifactReader, &transport, Some(&plan)).await;
        ensure!(matches!(completion.outcome, HttpOutcome::Completed), "{}", completion.outcome.message());
        let wire = String::from_utf8(received.recv().await.context("HTTP wire request")?)?.to_ascii_lowercase();
        ensure!(wire.starts_with("get /original/checked "));
        ensure!(wire.contains("x-root: root-value") && wire.contains("x-layer: request") && wire.contains("x-api-key: fixture-session-key"));
        ensure!(!wire.contains("x-drop:"));
        server.finish().await;
        let mut retargeted = definition.clone();
        let ProtocolDefinition::Http(http) = &mut retargeted.protocol else { unreachable!() };
        http.scripts.before = Some("request.url = 'http://127.0.0.1:9/rejected';".into());
        let rejected = execute_http_request_with_defaults(execute(retargeted), &TokioArtifactReader, &transport, Some(&plan)).await;
        ensure!(rejected.outcome.message().contains("origin"), "{}", rejected.outcome.message());
        ensure!(transport.opens.load(Ordering::SeqCst) == 1, "scope rejection must happen before transport admission");
        ensure!(!serde_json::to_string(&stored.configuration)?.contains("fixture-session-key"));
        ensure!(workspace.opened_request(request)?.definition == definition, "resolution cannot mutate the draft");

        let duplicate = workspace.duplicate_request(request, Some(child)).await?;
        ensure!(workspace.http_defaults_plan(duplicate).await?.configuration.requests[&duplicate] == stored.configuration.requests[&request]);
        workspace.delete_request(duplicate).await?;
        ensure!(!repository.load().await?.configuration.requests.contains_key(&duplicate));
        let duplicate_tree = workspace.duplicate_collection_tree(parent, None).await?;
        ensure!(repository.load().await?.configuration.collections.contains_key(&duplicate_tree.root_id));
        workspace.delete_collection_tree(duplicate_tree.root_id).await?;
        ensure!(repository.load().await?.configuration == stored.configuration);

        let review = workspace.preview_http_defaults_move(Member::Request { id: request }, Some(child), None, dynamic()).await?;
        ensure!(review.affected_http_requests == 1 && review.descriptions[0].contains("Before:") && review.descriptions[0].contains("After:"));
        ensure!(!review.descriptions[0].contains("root-value"));
        repository.save(&repository.load().await?).await?;
        ensure!(workspace.move_saved_item_reviewed(Member::Request { id: request }, Some(child), None, review.workspace_revision).await.is_err(), "stale review must not move");
        let review = workspace.preview_http_defaults_move(Member::Request { id: request }, Some(child), None, dynamic()).await?;
        workspace.move_saved_item_reviewed(Member::Request { id: request }, Some(child), None, review.workspace_revision).await?;
        let (_, unfiled) = workspace.http_defaults_plan(request).await?.apply(&definition, context())?;
        ensure!(unfiled.authentication.is_none() && !unfiled.headers.contains_key("x-root"));
        workspace.move_saved_item(Member::Request { id: request }, None, Some(child)).await?;
        let capture = workspace.capture_backup(CaptureOptions::default(), None).await?;
        for policy in [ArchivePolicy::Plaintext, ArchivePolicy::Portable] {
            let archive = capture.encode_archive(policy)?;
            ArchiveInspection::parse(&archive, None).await?;
            ensure!(!archive.contains("fixture-session-key"));
            if policy == ArchivePolicy::Portable { ensure!(!archive.contains("root-value")); }
        }
        let export = workspace.prepare_collection_export(CollectionExportScope::Selected { collections: vec![parent], requests: vec![], environments: vec![] }, CredentialPolicy::Include).await?.into_content();
        ensure!(export.contains("rustman-collections-http-defaults") && !export.contains(&parent.to_string()));
        let imported = DesktopWorkspace::create(Arc::new(storage.clone()), "Import acceptance".into()).await?;
        let preview = imported.preview_collection_import(&export, ConflictPolicy::Reject).await?;
        imported.import_collections(preview).await?;
        let imported_defaults = imported.http_defaults().load().await?.configuration;
        ensure!(imported_defaults.collections.len() == 2 && imported_defaults.requests.len() == 1);
        ensure!(imported_defaults.collections.values().filter_map(|c| c.authentication.as_ref()).all(|auth| auth.credential() != stored.configuration.collections[&parent].authentication.as_ref().unwrap().credential()));
        imported.capture_backup(CaptureOptions::default(), None).await?;
        let portable = workspace.export_collections(CredentialPolicy::Exclude).await?;
        ensure!(!portable.contains("root-value"));
        let preview = imported.preview_collection_import(&portable, ConflictPolicy::ImportAsCopies).await?;
        imported.import_collections(preview).await?;

        let mut disabled = repository.load().await?;
        disabled.configuration.requests.insert(request, RequestHttpDefaults { headers: DefaultsMode::Disabled, authentication: DefaultsMode::Disabled });
        repository.save(&disabled).await?;
        let (resolved, _) = workspace.http_defaults_plan(request).await?.apply(&definition, context())?;
        let ProtocolDefinition::Http(http) = resolved.protocol else { unreachable!() };
        ensure!(http.headers.is_empty() && matches!(http.auth, Authorization::None));
        Ok::<_, anyhow::Error>((workspace.workspace_id(), request, disabled.configuration))
    }.await;
    storage.close().await;
    let (workspace_id, request, expected) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut workspace = DesktopWorkspace::load(workspace_id, Arc::new(storage.clone())).await?;
        ensure!(workspace.http_defaults().load().await?.configuration == expected);
        workspace.delete_request(request).await?;
        ensure!(
            workspace
                .http_defaults()
                .load()
                .await?
                .configuration
                .requests
                .is_empty()
        );
        workspace
            .capture_backup(CaptureOptions::default(), None)
            .await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!("HTTP defaults acceptance passed: {}", root.display());
    Ok(())
}
