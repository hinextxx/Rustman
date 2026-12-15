//! Production storage failure/restart acceptance; no GUI or Runner shortcuts.
#[path = "support/populated_requests.rs"]
mod populated;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{ProtocolDefinition, RequestDefinition},
        WorkspaceId,
    },
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("missing storage executable")?);
    let root = PathBuf::from(args.next().ok_or("missing isolated artifact root")?);
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err(
            "Usage: scoped_save_recovery STORAGED ARTIFACTS".into(),
        );
    }
    let directory = root.join(format!("scoped-save-{}", WorkspaceId::new()));
    std::fs::create_dir_all(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Scoped saves".into()).await?;
    let workspace_id = workspace.workspace_id();
    let collection = workspace
        .create_collection(None, "Saved requests".into())
        .await?
        .value
        .id;
    let unrelated = workspace
        .create_definition(RequestDefinition::empty_http())
        .await?;
    let mut saved = Vec::new();
    for (label, protocol) in populated::protocols() {
        let id = workspace
            .create_definition(RequestDefinition {
                name: label.into(),
                protocol,
                variables: populated::rows(),
            })
            .await?;
        workspace.save_request(id, Some(collection)).await?;
        let mut edit = workspace.opened_request(id)?;
        edit.definition.name.push_str(" edited");
        let expected = edit.definition.clone();
        workspace
            .edit_request(id, edit.edit_revision, edit.definition)
            .await?;
        assert!(workspace.opened_request(id)?.is_dirty);
        workspace.save_request(id, Some(collection)).await?;
        assert!(!workspace.opened_request(id)?.is_dirty);
        assert!(workspace.opened_request(unrelated)?.is_dirty);
        saved.push((id, expected));
    }
    let failed = workspace
        .create_definition(RequestDefinition {
            name: "Interrupted first save".into(),
            protocol: ProtocolDefinition::Coap(Default::default()),
            variables: vec![],
        })
        .await?;
    // Shut down only this fixture's storage owner between draft creation and Save.
    owner.close().await;
    assert!(workspace
        .save_request(failed, Some(collection))
        .await
        .is_err());
    let draft = workspace.opened_request(failed)?;
    assert!(draft.is_dirty && draft.saved_revision.is_none());
    drop(workspace);
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace = DesktopWorkspace::load(workspace_id, Arc::new(owner.clone())).await?;
    assert!(workspace.opened_request(failed)?.is_dirty);
    assert!(workspace.opened_request(unrelated)?.is_dirty);
    let projection = workspace.projection().await?;
    assert_eq!(projection.workspace.requests.len(), saved.len());
    assert_eq!(projection.open_requests.len(), saved.len() + 2);
    for (id, definition) in &saved {
        let request = projection
            .workspace
            .requests
            .iter()
            .find(|r| r.saved.request_id == *id)
            .ok_or("missing saved request")?;
        assert_eq!(&request.saved.definition, definition);
        assert_eq!(&workspace.opened_request(*id)?.definition, definition);
        assert_eq!(request.collection_id, Some(collection));
    }
    workspace.save_request(failed, Some(collection)).await?;
    assert!(!workspace.opened_request(failed)?.is_dirty);
    assert!(workspace.opened_request(unrelated)?.is_dirty);
    assert_eq!(
        workspace.projection().await?.workspace.requests.len(),
        saved.len() + 1
    );
    owner.close().await;
    drop(workspace);
    std::fs::write(directory.join("result.txt"), "PASS: eleven populated network definitions first Save/edit/Save/restart with whole-definition equality and membership; inactive rows/auth and raw draft templates preserved; unrelated draft stays dirty; storage unavailable between draft creation and commit preserves one request identity for retry. Does not qualify GUI bindings or all TLS/session-auth variants.\n")?;
    println!(
        "PASS: scoped saves and unavailable storage recovery; {}",
        directory.display()
    );
    Ok(())
}
