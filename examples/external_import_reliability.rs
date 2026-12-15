//! Finite real-storage qualification, independent of unit-test targets.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::request::RequestDefinition,
    exchange::ConflictPolicy,
    import::{ImportBundle, ImportCollection, ImportEnvironment, ImportEnvironmentEntry},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

fn bundle() -> ImportBundle {
    let mut root = ImportCollection::new("External fixture");
    let mut nested = ImportCollection::new("Nested");
    nested.requests.push(RequestDefinition::empty_http());
    root.children.push(nested);
    ImportBundle {
        root,
        warnings: Vec::new(),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--inspect-native") {
        return tokio::time::timeout(Duration::from_secs(60), inspect_native()).await?;
    }
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}

async fn inspect_native() -> Result<()> {
    let root =
        PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join("external-import-native");
    ensure!(
        root.join(".rustman-dev-native").is_file(),
        "Only inspect the marked acceptance workspace"
    );
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let storage = TursoStorageClient::connect_existing(
        &worker,
        &root.join("rustman.db"),
        StorageLimits::default(),
    )
    .await?;
    let result = async {
        let records = Arc::new(storage.clone());
        let catalog = rustman_application::catalog::WorkspaceCatalog::new(records.clone());
        let workspaces = catalog.list_workspaces(None, 10).await?;
        ensure!(workspaces.items.len() == 1);
        let application = rustman_application::workspace::WorkspaceApplication::new(
            workspaces.items[0].value.id,
            records,
        );
        let projection = application.projection().await?;
        ensure!(projection.workspace.value.selected_environment.is_none());
        ensure!(projection.collections.len() == 5);
        let environment = projection
            .environments
            .iter()
            .find(|e| e.value.name == "Reviewed environment")
            .unwrap();
        ensure!(environment.value.entries.len() == 2);
        let note = environment
            .value
            .entries
            .iter()
            .find(|e| e.key == "NOTE")
            .unwrap();
        ensure!(!note.enabled && note.value == " exact\nvalue ");
        ensure!(
            projection
                .requests
                .iter()
                .any(|r| r.saved.definition.name == "Imported request")
        );
        ensure!(
            projection.history.len() == 1,
            "Only the explicitly sent GET should have an execution record"
        );
        Ok::<_, anyhow::Error>(serde_json::json!({
            "collections": projection.collections.len(), "requests": projection.requests.len(),
            "environments": projection.environments.len(), "executions": projection.history.len(),
            "selected_environment": null, "disabled_multiline_value_retained": true,
            "evidence": "Internal loopback; not external-format conformance"
        }))
    }
    .await;
    storage.close().await;
    let evidence = result?;
    std::fs::write(
        root.join("import-persistence-evidence.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("Native import persistence verified: {evidence}");
    Ok(())
}

async fn qualify() -> Result<()> {
    qualify_conversions()?;
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("external-import-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let ws =
            DesktopWorkspace::create(Arc::new(storage.clone()), "External imports".into()).await?;
        let preview = ws
            .prepare_external_collection_import(bundle(), ConflictPolicy::Reject)
            .await?;
        ensure!(preview.preview().collections == 2 && preview.preview().requests == 1);
        ensure!(ws.projection().await?.workspace.collections.is_empty());
        let receipt = ws.apply_external_import(preview).await?;
        ensure!(receipt.requests.len() == 1 && receipt.root.is_some());
        ensure!(ws.projection().await?.open_requests.is_empty());
        ensure!(
            ws.prepare_external_collection_import(bundle(), ConflictPolicy::Reject)
                .await
                .is_err()
        );
        let stale = ws
            .prepare_external_collection_import(bundle(), ConflictPolicy::ImportAsCopies)
            .await?;
        ws.create_collection(None, "Concurrent change".into())
            .await?;
        let before = ws.projection().await?;
        ensure!(matches!(
            ws.apply_external_import(stale).await,
            Err(StorageError::Conflict)
        ));
        ensure!(
            before.workspace.workspace.revision
                == ws.projection().await?.workspace.workspace.revision
        );

        let environment = ImportEnvironment {
            name: "Imported environment".into(),
            entries: vec![ImportEnvironmentEntry {
                key: "TOKEN".into(),
                value: " exact\nvalue ".into(),
                enabled: false,
            }],
            warnings: Vec::new(),
        };
        let mut invalid = environment.clone();
        invalid.entries.push(invalid.entries[0].clone());
        ensure!(
            ws.prepare_external_environment_import(invalid, ConflictPolicy::Reject)
                .await
                .is_err()
        );
        ensure!(ws.projection().await?.workspace.environments.is_empty());
        let env = ws
            .prepare_external_environment_import(environment, ConflictPolicy::Reject)
            .await?;
        ws.apply_external_import(env).await?;
        ensure!(
            ws.projection()
                .await?
                .workspace
                .workspace
                .value
                .selected_environment
                .is_none()
        );

        let mut oversized = bundle();
        oversized.root.requests = vec![RequestDefinition::empty_http(); 400];
        let revision = ws.projection().await?.workspace.workspace.revision;
        ensure!(
            ws.prepare_external_collection_import(oversized, ConflictPolicy::ImportAsCopies)
                .await
                .is_err()
        );
        ensure!(revision == ws.projection().await?.workspace.workspace.revision);
        Ok::<_, anyhow::Error>(ws.workspace_id())
    }
    .await;
    storage.close().await;
    let id = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let ws = DesktopWorkspace::load(id, Arc::new(storage.clone())).await?;
        let snapshot = ws.projection().await?;
        ensure!(
            snapshot.workspace.collections.len() == 3 && snapshot.workspace.requests.len() == 1
        );
        ensure!(snapshot.workspace.environments.len() == 1);
        let entry = &snapshot.workspace.environments[0].value.entries[0];
        ensure!(!entry.enabled && entry.value == " exact\nvalue ");
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!("External import acceptance passed: {}", root.display());
    Ok(())
}

fn qualify_conversions() -> Result<()> {
    use rustman_application::import::review::{Format, review};
    let postman = r#"{"info":{"name":"Fixture","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"Read","request":{"method":"GET","url":"http://127.0.0.1:8000/hello","auth":{"type":"bearer","bearer":[{"key":"token","value":"PRIVATE-SENTINEL"}]}}}]}"#;
    let accepted = review(postman, Format::PostmanCollection, "Fixture", "Request");
    ensure!(!accepted.blocked() && accepted.payload.is_some());
    ensure!(!format!("{:?}", accepted.diagnostics).contains("PRIVATE-SENTINEL"));
    let unsupported = postman.replace("\"type\":\"bearer\"", "\"type\":\"oauth2\"");
    let rejected = review(
        &unsupported,
        Format::PostmanCollection,
        "Fixture",
        "Request",
    );
    ensure!(rejected.blocked() && rejected.payload.is_none());
    ensure!(
        rejected
            .diagnostics
            .iter()
            .any(|d| d.path == "/item/0/request/auth")
    );
    ensure!(!format!("{:?}", rejected.diagnostics).contains("PRIVATE-SENTINEL"));
    let inherited_policy = postman.replacen(
        "{",
        "{\"protocolProfileBehavior\":{\"followRedirects\":false},",
        1,
    );
    ensure!(review(&inherited_policy, Format::PostmanCollection, "", "").blocked());
    let missing_query_key = postman.replace("\"url\":\"http://127.0.0.1:8000/hello\"", "\"url\":{\"raw\":\"http://127.0.0.1:8000/hello\",\"query\":[{\"value\":\"PRIVATE-SENTINEL\"}]}");
    let rejected = review(&missing_query_key, Format::PostmanCollection, "", "");
    ensure!(
        rejected.blocked() && !format!("{:?}", rejected.diagnostics).contains("PRIVATE-SENTINEL")
    );
    let environment =
        r#"{"name":"Env","values":[{"key":"A","value":"one"},{"key":" A ","value":"two"}]}"#;
    ensure!(review(environment, Format::PostmanEnvironment, "", "").blocked());
    ensure!(review("curl -k https://127.0.0.1", Format::Curl, "Curl", "Get").blocked());
    ensure!(
        review(
            "curl http://127.0.0.1:8000/hello",
            Format::Curl,
            "Curl",
            "Get"
        )
        .payload
        .is_some()
    );
    let openapi = "openapi: 3.0.3\ninfo: {title: API, version: '1'}\npaths:\n  /hello:\n    get:\n      responses: {'200': {description: OK}}\n";
    ensure!(review(openapi, Format::OpenApi, "", "").payload.is_some());
    let unresolved = "openapi: 3.0.3\ninfo: {title: API, version: '1'}\npaths:\n  /hello:\n    $ref: https://example.invalid/PRIVATE-SENTINEL\n";
    let result = review(unresolved, Format::OpenApi, "", "");
    ensure!(result.blocked() && !format!("{:?}", result.diagnostics).contains("PRIVATE-SENTINEL"));
    Ok(())
}
