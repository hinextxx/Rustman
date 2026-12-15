//! Real storage acceptance for the default positive diagnostic allowlist.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    diagnostics::{ControllerResources, DiagnosticSnapshot},
    domain::{
        request::{HttpBody, HttpDefinition, ProtocolDefinition, RequestDefinition},
        ExecutionId,
    },
};
use rustman_infrastructure::{
    export::write_export_file,
    storage::{StorageLimits, TursoStorageClient},
};
use std::{path::PathBuf, sync::Arc, time::Duration};
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
async fn qualify() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("diagnostic-export")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let result = exercise(&owner, &root).await;
    owner.close().await;
    result?;
    println!(
        "PASS: allowlisted diagnostic preview/publication excludes seeded secrets; {}",
        root.display()
    );
    Ok(())
}
async fn exercise(
    owner: &TursoStorageClient,
    root: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let seed = "PRIVATE-diagnostic-canary-634721";
    let mut workspace = DesktopWorkspace::create(Arc::new(owner.clone()), seed.into()).await?;
    let collection = workspace
        .create_collection(None, seed.into())
        .await?
        .value
        .id;
    let request = workspace
        .create_definition(RequestDefinition::new(
            seed,
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://127.0.0.1:1/{seed}?token={seed}"),
                body: HttpBody::Text {
                    content: format!("{seed}: /private/secret.pem"),
                    media_type: None,
                },
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let environment = workspace.create_environment(seed.into()).await?.value.id;
    workspace
        .add_environment_entry(environment, seed.into(), seed.into())
        .await?;
    let before = workspace.projection().await?;
    let snapshot = DiagnosticSnapshot::capture(&before, ControllerResources::default(), None);
    let preview = snapshot.encode()?;
    assert!(preview.len() < 16 * 1024);
    for forbidden in [seed, "/private/secret.pem", "127.0.0.1", "workspace.db"] {
        assert!(!preview.contains(forbidden));
    }
    let json: serde_json::Value = serde_json::from_str(&preview)?;
    assert_eq!(json["workspace"]["requests"], 1);
    assert_eq!(json["workspace"]["environments"], 1);
    assert!(json["process_worker_count"].is_null());
    assert!(
        !root.join("diagnostics.json").exists(),
        "Preview must not publish a file"
    );
    write_export_file(root.join("diagnostics.json"), preview.clone()).await?;
    assert_eq!(
        tokio::fs::read_to_string(root.join("diagnostics.json")).await?,
        preview
    );
    assert_eq!(
        workspace.projection().await?.workspace.workspace.revision,
        before.workspace.workspace.revision
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(root.join("diagnostics.json"))?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    Ok(())
}
