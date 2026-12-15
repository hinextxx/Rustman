//! Finite offline parser and real-storage acceptance, not a unit-test target.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    exchange::ConflictPolicy,
    import::{
        openapi_catalog::{MAX_OPERATIONS, OpenApiCatalog},
        review::{self, Format, Payload},
    },
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};

fn document() -> Value {
    json!({
        "openapi": "3.0.3", "info": {"title": "Selected operations", "version": "1"},
        "servers": [{"url": "http://127.0.0.1:9"}], "security": [{"Basic": []}],
        "paths": {
            "/users/{id}": {
                "parameters": [{"$ref": "#/components/parameters/Id"}],
                "get": {"summary": "Fetch user", "parameters": [{"name":"q", "in":"query", "schema":{"type":"string", "default":"example"}}], "responses":{"200":{"description":"ok"}}},
                "post": {"summary":"Update user", "requestBody":{"$ref":"#/components/requestBodies/User"}, "responses":{"200":{"description":"ok"}}}
            },
            "/cookie": {"get":{"parameters":[{"name":"session", "in":"cookie", "schema":{"type":"string"}}], "responses":{"200":{"description":"ok"}}}},
            "/external": {"get":{"parameters":[{"$ref":"https://invalid.example/no-fetch.json"}], "responses":{"200":{"description":"ok"}}}},
            "/api-key": {"get":{"security":[{"Key":[]}], "responses":{"200":{"description":"ok"}}}},
            "/referenced": {"$ref":"https://invalid.example/no-fetch-path.json"}
        },
        "components": {
            "parameters": {"Id":{"name":"id", "in":"path", "required":true, "schema":{"type":"integer", "default":7}}},
            "requestBodies": {"User":{"content":{"application/json":{"example":{"hello":"world"}, "schema":{"type":"object"}}}}},
            "securitySchemes": {"Basic":{"type":"http","scheme":"basic"}, "Key":{"type":"apiKey","in":"header","name":"x-api-key"}}
        }
    })
}

fn index(catalog: &OpenApiCatalog, method: &str, path: &str) -> usize {
    catalog
        .operations()
        .iter()
        .position(|op| op.method == method && op.path == path)
        .unwrap()
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let source = document();
    let encoded = serde_json::to_string(&source)?;
    let catalog = OpenApiCatalog::parse(&encoded).map_err(anyhow::Error::msg)?;
    ensure!(catalog.operations().len() == 5 && catalog.referenced_paths() == 1);
    let get = index(&catalog, "get", "/users/{id}");
    let post = index(&catalog, "post", "/users/{id}");
    let selected = catalog
        .selection_source(&[post, get])
        .map_err(anyhow::Error::msg)?;
    let subset: Value = serde_json::from_str(&selected)?;
    ensure!(
        subset["components"] == source["components"] && subset["security"] == source["security"]
    );
    ensure!(subset["paths"].as_object().unwrap().len() == 1);
    ensure!(
        subset["paths"]["/users/{id}"]["parameters"]
            == source["paths"]["/users/{id}"]["parameters"]
    );
    ensure!(review::review(&encoded, Format::OpenApi, "", "").blocked());
    let inspected = catalog.inspect(post).map_err(anyhow::Error::msg)?;
    ensure!(
        inspected
            .template
            .as_ref()
            .is_some_and(|text| text.contains("hello")
                && text.contains("world")
                && text.contains("{{id}}"))
    );
    ensure!(!inspected.preview_limited);
    for path in ["/cookie", "/external", "/api-key"] {
        let inspected = catalog
            .inspect(index(&catalog, "get", path))
            .map_err(anyhow::Error::msg)?;
        ensure!(
            inspected.template.is_none()
                && inspected
                    .diagnostics
                    .iter()
                    .any(|d| d.severity == review::Severity::Error)
        );
    }
    for indices in [vec![], vec![get, get], vec![usize::MAX], vec![get; 257]] {
        ensure!(catalog.selection_source(&indices).is_err());
    }
    let mut unsupported = source.clone();
    unsupported["security"] = json!([{"Key":[]}]);
    let unsupported =
        OpenApiCatalog::parse(&serde_json::to_string(&unsupported)?).map_err(anyhow::Error::msg)?;
    ensure!(
        unsupported
            .inspect(get)
            .map_err(anyhow::Error::msg)?
            .template
            .is_none(),
        "inherited unsupported security must survive subset selection"
    );
    let mut large = source.clone();
    large["components"]["requestBodies"]["User"]["content"]["application/json"]["example"] =
        json!("x".repeat(10000));
    let large =
        OpenApiCatalog::parse(&serde_json::to_string(&large)?).map_err(anyhow::Error::msg)?;
    ensure!(
        large
            .inspect(post)
            .map_err(anyhow::Error::msg)?
            .preview_limited
    );
    ensure!(OpenApiCatalog::parse("openapi: [invalid").is_err());
    let mut too_many = source.clone();
    too_many["paths"] = json!({});
    for i in 0..=MAX_OPERATIONS {
        too_many["paths"][format!("/path-{i}")] = source["paths"]["/cookie"].clone();
    }
    ensure!(OpenApiCatalog::parse(&serde_json::to_string(&too_many)?).is_err());

    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("openapi-explorer-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Offline selection".into()).await?;
        let reviewed = review::review(&selected, Format::OpenApi, "", "");
        let Some(Payload::Collection(bundle)) = reviewed.payload else {
            anyhow::bail!("qualified selection missing")
        };
        let plan = workspace
            .prepare_external_collection_import(bundle.clone(), ConflictPolicy::Reject)
            .await?;
        ensure!(plan.preview().requests == 2);
        ensure!(
            workspace.projection().await?.workspace.requests.is_empty(),
            "preview must not import"
        );
        workspace.apply_external_import(plan).await?;
        ensure!(
            workspace
                .prepare_external_collection_import(bundle.clone(), ConflictPolicy::Reject)
                .await
                .is_err()
        );
        let stale = workspace
            .prepare_external_collection_import(bundle, ConflictPolicy::ImportAsCopies)
            .await?;
        workspace
            .create_collection(None, "Concurrent edit".into())
            .await?;
        ensure!(matches!(
            workspace.apply_external_import(stale).await,
            Err(StorageError::Conflict)
        ));
        let projection = workspace.projection().await?;
        ensure!(
            projection.workspace.requests.len() == 2
                && projection.workspace.history.is_empty()
                && projection.open_requests.is_empty()
        );
        Ok::<_, anyhow::Error>(workspace.workspace_id())
    }
    .await;
    storage.close().await;
    let workspace = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        let projection = workspace.projection().await?;
        ensure!(
            projection.workspace.requests.len() == 2 && projection.workspace.history.is_empty()
        );
        ensure!(
            projection.workspace.requests.iter().all(|request| !request
                .saved
                .definition
                .name
                .contains("cookie"))
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    std::fs::write(root.join("source.json"), encoded)?;
    std::fs::write(root.join("selected.json"), selected)?;
    std::fs::write(
        root.join("evidence.json"),
        serde_json::to_vec_pretty(&json!({
            "operations":5,"referenced_paths_not_fetched":1,"selected_imports":2,
            "root_and_path_policy_retained":true,"unsupported_selected_semantics_rejected":true,
            "invalid_selection_rejected":true,"preview_bounded":true,"stale_commit_rejected":true,
            "restart":true,"execution_history":0,"evidence":"Offline templates and internal storage; not OpenAPI conformance"
        }))?,
    )?;
    println!("OpenAPI explorer acceptance passed: {}", root.display());
    Ok(())
}
