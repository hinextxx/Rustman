//! Finite offline conversion and production-storage acceptance; no request execution.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::request::{Authorization, HttpBody, ProtocolDefinition},
    exchange::ConflictPolicy,
    import::{
        catalog::Catalog,
        har::HarCatalog,
        review::{self, Format, Payload},
    },
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};

fn request() -> Value {
    json!({"method":"GET", "url":"http://127.0.0.1:9/private?token=PRIVATE_QUERY", "httpVersion":"HTTP/1.1", "cookies":[], "headers":[{"name":"X-Repeat", "value":"first"}, {"name":"X-Repeat", "value":"second"}, {"name":"Authorization", "value":"Bearer PRIVATE_TOKEN"}], "queryString":[{"name":"token", "value":"PRIVATE_QUERY"}], "headersSize":-1, "bodySize":0})
}
fn document(requests: Vec<Value>) -> String {
    json!({"log":{"version":"1.2", "creator":{"name":"Rustman acceptance", "version":"1"}, "entries":requests.into_iter().map(|request| json!({"request":request, "response":{"content":{"text":"RESPONSE_NOT_IMPORTED"}}, "timings":{}, "cache":{}})).collect::<Vec<_>>()}}).to_string()
}
fn blocked(request: Value) -> Result<()> {
    let source = document(vec![request]);
    let catalog = HarCatalog::parse(&source).map_err(anyhow::Error::msg)?;
    let review = catalog.review(&[0]);
    ensure!(review.blocked() && review.payload.is_none());
    ensure!(
        review
            .diagnostics
            .iter()
            .all(|d| !d.message.contains("PRIVATE_"))
    );
    ensure!(
        catalog
            .inspect(0)
            .map_err(anyhow::Error::msg)?
            .template
            .is_none()
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let mut text = request();
    text["method"] = json!("POST");
    text["bodySize"] = json!(26);
    let body = "{\"value\":\"PRIVATE_BODY\"}\r\n";
    text["bodySize"] = json!(body.len());
    text["postData"] = json!({"mimeType":"application/json", "text":body});
    let mut form = request();
    form["method"] = json!("POST");
    form["bodySize"] = json!("x=one+two&x=&unicode=%C3%A9".len());
    form["postData"] = json!({"mimeType":"application/x-www-form-urlencoded", "params":[{"name":"x", "value":"one two"},{"name":"x", "value":""},{"name":"unicode", "value":"é"}]});
    let mut invalid = text.clone();
    invalid["bodySize"] = json!(999);
    let source = document(vec![request(), text.clone(), form.clone(), invalid.clone()]);
    let catalog = HarCatalog::parse(&source).map_err(anyhow::Error::msg)?;
    ensure!(catalog.entries().len() == 4);
    ensure!(
        catalog
            .entries()
            .iter()
            .all(|entry| !entry.path.contains("PRIVATE_") && !entry.path.contains('?'))
    );
    ensure!(!format!("{catalog:?}").contains("PRIVATE_"));
    ensure!(catalog.review(&[0, 3]).blocked());
    for indices in [vec![], vec![0, 0], vec![4], vec![0; 257]] {
        ensure!(catalog.review(&indices).blocked());
    }
    let review = catalog.review(&[0, 1, 2]);
    ensure!(!review.blocked() && review.diagnostics.len() == 2);
    let Some(Payload::Collection(bundle)) = review.payload else {
        anyhow::bail!("qualified HAR selection missing")
    };
    ensure!(bundle.root.requests.len() == 3);
    let ProtocolDefinition::Http(get) = &bundle.root.requests[0].protocol else {
        unreachable!()
    };
    ensure!(
        get.headers.len() == 3
            && get.headers[0].value == "first"
            && get.headers[1].value == "second"
    );
    ensure!(get.parameters.is_empty() && get.url.ends_with("?token=PRIVATE_QUERY"));
    ensure!(
        matches!(get.auth, Authorization::None)
            && get.scripts.before.is_none()
            && get.scripts.after.is_none()
    );
    let ProtocolDefinition::Http(post) = &bundle.root.requests[1].protocol else {
        unreachable!()
    };
    ensure!(
        matches!(&post.body, HttpBody::Text {content, media_type} if content == body && media_type.as_deref() == Some("application/json"))
    );
    let ProtocolDefinition::Http(post_form) = &bundle.root.requests[2].protocol else {
        unreachable!()
    };
    ensure!(
        matches!(&post_form.body, HttpBody::Text {content, ..} if content == "x=one+two&x=&unicode=%C3%A9")
    );
    let preview = catalog
        .inspect(1)
        .map_err(anyhow::Error::msg)?
        .template
        .unwrap();
    ensure!(
        preview.contains("PRIVATE_TOKEN")
            && preview.contains("PRIVATE_BODY")
            && !preview.contains("RESPONSE_NOT_IMPORTED")
    );
    let generic = Catalog::parse(&source, Format::Har).map_err(anyhow::Error::msg)?;
    ensure!(
        generic.entries().len() == 4
            && generic.format() == Format::Har
            && generic
                .review(&[0])
                .map_err(anyhow::Error::msg)?
                .payload
                .is_some()
    );
    ensure!(review::review(&source, Format::Har, "", "").blocked());
    ensure!(HarCatalog::parse(&format!("\u{feff}{}", document(vec![request()]))).is_ok());
    ensure!(HarCatalog::parse("{bad").is_err());
    ensure!(HarCatalog::parse(&document(vec![])).is_err());
    ensure!(HarCatalog::parse(&document(vec![request(); 2049])).is_err());
    ensure!(HarCatalog::parse(&document(vec![request()]).replace("\"1.2\"", "\"1.3\"")).is_err());
    for (key, value) in [
        ("bodySize", json!(-1)),
        ("bodySize", json!(5)),
        ("method", json!("CONNECT")),
        ("url", json!("https://user:secret@example.com/")),
        ("queryString", json!([])),
        ("_unsupported", json!(true)),
    ] {
        let mut bad = request();
        bad[key] = value;
        blocked(bad)?;
    }
    blocked(invalid)?;
    let mut bad = text.clone();
    bad["postData"]["params"] = json!([]);
    blocked(bad)?;
    let mut bad = text.clone();
    bad["postData"]["encoding"] = json!("base64");
    blocked(bad)?;
    let mut bad = text.clone();
    bad["postData"]["mimeType"] = json!("application/octet-stream");
    blocked(bad)?;
    let mut bad = text.clone();
    bad["postData"]["mimeType"] = json!("text/plain; charset=iso-8859-1");
    blocked(bad)?;
    let mut bad = form;
    bad["postData"]["params"][0]["fileName"] = json!("/must/not/read");
    blocked(bad)?;
    for (name, value) in [
        ("X-Bad\rName", "value"),
        ("X-Bad", "line\r\nbreak"),
        ("Content-Type", "text/html"),
        ("Content-Length", "999"),
        ("Content-Encoding", "gzip"),
        ("Transfer-Encoding", "chunked"),
    ] {
        let mut bad = text.clone();
        bad["headers"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":name,"value":value}));
        blocked(bad)?;
    }
    let mut bad = request();
    bad["cookies"] = json!([{"name":"session","value":"PRIVATE_COOKIE"}]);
    blocked(bad.clone())?;
    bad["headers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"Cookie","value":"session=PRIVATE_COOKIE"}));
    ensure!(
        !HarCatalog::parse(&document(vec![bad]))
            .map_err(anyhow::Error::msg)?
            .review(&[0])
            .blocked()
    );
    let mut large = text;
    large["postData"]["text"] = json!("x".repeat(10000));
    large["bodySize"] = json!(10000);
    ensure!(
        HarCatalog::parse(&document(vec![large]))
            .map_err(anyhow::Error::msg)?
            .inspect(0)
            .map_err(anyhow::Error::msg)?
            .preview_limited
    );

    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("har-import-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "HAR acceptance".into()).await?;
        let cancelled = workspace
            .prepare_external_collection_import(bundle.clone(), ConflictPolicy::Reject)
            .await?;
        ensure!(cancelled.preview().requests == 3);
        drop(cancelled);
        ensure!(workspace.projection().await?.workspace.requests.is_empty());
        let plan = workspace
            .prepare_external_collection_import(bundle.clone(), ConflictPolicy::Reject)
            .await?;
        workspace.apply_external_import(plan).await?;
        ensure!(
            workspace
                .prepare_external_collection_import(bundle.clone(), ConflictPolicy::Reject)
                .await
                .is_err()
        );
        let stale = workspace
            .prepare_external_collection_import(bundle.clone(), ConflictPolicy::ImportAsCopies)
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
            projection.workspace.requests.len() == 3
                && projection.workspace.history.is_empty()
                && projection.open_requests.is_empty()
        );
        Ok::<_, anyhow::Error>(workspace.workspace_id())
    }
    .await;
    storage.close().await;
    let id = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(id, Arc::new(storage.clone())).await?;
        let projection = workspace.projection().await?;
        ensure!(
            projection.workspace.requests.len() == 3 && projection.workspace.history.is_empty()
        );
        for expected in &bundle.root.requests {
            ensure!(
                projection
                    .workspace
                    .requests
                    .iter()
                    .any(|saved| &saved.saved.definition == expected)
            );
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    std::fs::write(root.join("synthetic-source.har"), source)?;
    std::fs::write(
        root.join("evidence.json"),
        serde_json::to_vec_pretty(
            &json!({"selected_requests":3,"duplicate_headers_and_form_keys":true,"sensitive_preview_disclosed":true,"truncated_and_ambiguous_requests_blocked":true,"cancel_no_write":true,"atomic_conflict_and_restart":true,"execution_history":0,"response_import":false,"evidence":"Offline HAR 1.2 subset and internal storage, not wire replay or native GUI acceptance"}),
        )?,
    )?;
    println!("HAR request import acceptance passed: {}", root.display());
    Ok(())
}
