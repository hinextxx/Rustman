//! Production projection, Turso restart and real HTTP multipart acceptance.
#![allow(dead_code)]
#[path = "../src/gui/retention.rs"]
pub(crate) mod retention;
mod gui {
    pub(crate) use crate::retention;
}
#[path = "../src/gui/snapshot.rs"]
mod snapshot;

use anyhow::{Context, Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::*,
    environment::{DynamicValues, TemplateContext},
    export::{RequestExportFormat, export_prepared_request},
    preparation::{
        ArtifactError, ArtifactReader, MAX_ARTIFACT_BYTES, PreparationError,
        prepare_request_with_artifacts,
    },
    protocol::*,
};
use rustman_infrastructure::{
    artifact::TokioArtifactReader,
    storage::{StorageLimits, TursoStorageClient},
};
use rustman_network::{
    HttpAdapter,
    test_support::{LocalHttpResponse, LocalHttpServer},
};
use std::{sync::Arc, time::Duration};

fn context() -> TemplateContext {
    TemplateContext::capture(
        [],
        DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("multipart-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let path = root.join("original.bin");
    let bytes = vec![0, 255, 128, 13, 10, 1, 2, 3];
    tokio::fs::write(&path, &bytes).await?;
    ensure!(matches!(
        TokioArtifactReader
            .read(root.to_str().context("directory path")?, 64)
            .await,
        Err(ArtifactError::Unavailable)
    ));
    ensure!(matches!(
        TokioArtifactReader
            .read(root.join("missing").to_str().context("missing path")?, 64)
            .await,
        Err(ArtifactError::Unavailable)
    ));
    let oversized = root.join("oversized.bin");
    tokio::fs::File::create(&oversized)
        .await?
        .set_len(MAX_ARTIFACT_BYTES + 1)
        .await?;
    ensure!(matches!(
        TokioArtifactReader
            .read(
                oversized.to_str().context("oversized path")?,
                MAX_ARTIFACT_BYTES
            )
            .await,
        Err(ArtifactError::TooLarge { .. })
    ));
    let empty = root.join("empty.bin");
    tokio::fs::write(&empty, []).await?;
    ensure!(
        TokioArtifactReader
            .read(empty.to_str().context("empty path")?, 0)
            .await?
            .bytes
            .is_empty()
    );
    let part = |name: &str, value| MultipartPart {
        enabled: true,
        name: name.into(),
        value,
    };
    let original = HttpBody::Multipart {
        parts: vec![
            part(
                "label",
                PartValue::Text {
                    content: "!!literal-not-a-file".into(),
                },
            ),
            part(
                "label",
                PartValue::Text {
                    content: "second".into(),
                },
            ),
            part(
                "file",
                PartValue::NamedFile {
                    path: path.to_str().context("path")?.into(),
                    file_name: "uploaded.bin".into(),
                    media_type: Some("application/octet-stream".into()),
                },
            ),
            MultipartPart {
                enabled: false,
                name: "disabled".into(),
                value: PartValue::File {
                    path: "/missing/disabled-file".into(),
                    media_type: None,
                },
            },
        ],
    };
    let projected = snapshot::RequestBodyItem::from(&original);
    ensure!(matches!(
        projected,
        snapshot::RequestBodyItem::MultipartParts(_)
    ));
    let encoded = serde_json::to_vec(&projected)?;
    let restored: HttpBody = serde_json::from_slice::<snapshot::RequestBodyItem>(&encoded)?.into();
    ensure!(
        restored == original,
        "GUI projection must retain file type and metadata"
    );

    let (sent, mut captured) = tokio::sync::mpsc::channel(1);
    let server = LocalHttpServer::spawn(1, move |_, request| {
        sent.try_send(request.to_vec())
            .expect("one bounded request");
        LocalHttpResponse::json("{\"accepted\":true}")
    })
    .await;
    let definition = RequestDefinition::new(
        "Multipart workflow",
        ProtocolDefinition::Http(HttpDefinition {
            method: HttpMethod::Post,
            url: server.url("/upload"),
            body: restored,
            ..Default::default()
        }),
    );
    let invalid = RequestDefinition::new(
        "Invalid filename",
        ProtocolDefinition::Http(HttpDefinition {
            url: "http://127.0.0.1/".into(),
            body: HttpBody::Multipart {
                parts: vec![part(
                    "file",
                    PartValue::NamedFile {
                        path: root
                            .join("missing")
                            .to_str()
                            .context("missing path")?
                            .into(),
                        file_name: "../bad.bin".into(),
                        media_type: None,
                    },
                )],
            },
            ..Default::default()
        }),
    );
    ensure!(
        matches!(
            prepare_request_with_artifacts(&invalid, context(), &TokioArtifactReader).await,
            Err(PreparationError::InvalidMultipartFileName)
        ),
        "invalid filename fails before file I/O"
    );
    let worker =
        std::path::PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("storage/workspace.db");
    std::fs::create_dir(root.join("storage"))?;
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Multipart fixture".into()).await?;
        let request = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(request, None).await?;
        Ok::<_, anyhow::Error>((workspace.workspace_id(), request))
    }
    .await;
    storage.close().await;
    let (workspace_id, request_id) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(workspace_id, Arc::new(storage.clone())).await?;
        ensure!(
            workspace.opened_request(request_id)?.definition == definition,
            "Turso restart round trip"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;

    let prepared =
        prepare_request_with_artifacts(&definition, context(), &TokioArtifactReader).await?;
    let export = export_prepared_request(RequestExportFormat::RustReqwest, &prepared)?;
    let literal = export
        .split(".body(vec!")
        .nth(1)
        .and_then(|body| body.split(')').next())
        .context("exported byte vector")?;
    let exported: Vec<u8> = serde_json::from_str(literal)?;
    ensure!(
        String::from_utf8_lossy(&exported).contains("uploaded.bin"),
        "exported bytes retain filename"
    );
    ensure!(
        exported.windows(bytes.len()).any(|window| window == bytes),
        "exported bytes retain binary file"
    );
    let mut adapter = HttpAdapter::default();
    let session = SessionId::new("multipart-fixture")?;
    let (events, mut responses) = tokio::sync::mpsc::channel(16);
    adapter
        .connect(session.clone(), prepared.config, events.clone())
        .await?;
    adapter
        .execute(&session, prepared.operation, events.clone())
        .await?;
    let request = captured.recv().await.context("captured HTTP request")?;
    let text = String::from_utf8_lossy(&request);
    ensure!(
        text.matches("name=\"label\"").count() == 2,
        "duplicate field names"
    );
    ensure!(text.contains("!!literal-not-a-file") && text.contains("filename=\"uploaded.bin\""));
    ensure!(text.contains("application/octet-stream") && !text.contains("name=\"disabled\""));
    ensure!(
        request.windows(bytes.len()).any(|window| window == bytes),
        "exact binary bytes"
    );
    while let Ok(event) = responses.try_recv() {
        ensure!(
            !matches!(event, ProtocolEvent::Error { .. }),
            "transport error"
        );
    }
    adapter.disconnect(&session, events).await?;
    server.finish().await;
    std::fs::write(
        root.join("receipt.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "projection": "typed round trip", "storage": "Turso worker restart", "transport": "real HTTP loopback",
            "checks": ["repeated names", "literal !! text", "named binary file", "disabled missing file", "Rust code export"],
            "external_qualification": false
        }))?,
    )?;
    println!("Multipart workflow passed: {}", root.display());
    Ok(())
}
