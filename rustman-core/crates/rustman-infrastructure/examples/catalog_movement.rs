//! Isolated production-Turso integration; no unit suite or protocol execution.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        CollectionId, RunProfileId, WorkspaceId,
        catalog::{MAX_COLLECTION_DEPTH, Member},
        request::RequestDefinition,
    },
    runner::{RunOptions, RunProfile},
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
        return Err("Usage: catalog_movement STORAGED ARTIFACTS".into());
    }
    let directory = root.join(format!("catalog-movement-{}", WorkspaceId::new()));
    std::fs::create_dir_all(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Movement".into()).await?;
    let workspace_id = workspace.workspace_id();
    let a = workspace
        .create_collection(None, "A".into())
        .await?
        .value
        .id;
    let b = workspace
        .create_collection(None, "B".into())
        .await?
        .value
        .id;
    let child = workspace
        .create_collection(Some(a), "Child".into())
        .await?
        .value
        .id;
    let request = workspace
        .create_definition(RequestDefinition::empty_http())
        .await?;
    workspace.save_request(request, Some(child)).await?;
    let saved_revision = workspace.opened_request(request)?.saved_revision;
    let mut draft = workspace.opened_request(request)?;
    draft.definition.name = "Unsaved edit".into();
    workspace
        .edit_request(request, draft.edit_revision, draft.definition)
        .await?;
    let unrelated = workspace
        .create_definition(RequestDefinition::empty_http())
        .await?;
    let original_tabs = workspace.projection().await?.desktop.value.open_requests;
    workspace
        .move_saved_item(Member::Collection { id: a }, None, Some(b))
        .await?;
    let moved = workspace.projection().await?;
    assert_eq!(
        moved
            .workspace
            .collections
            .iter()
            .find(|c| c.value.id == a)
            .unwrap()
            .value
            .parent_id,
        Some(b)
    );
    assert_eq!(moved.workspace.requests[0].collection_id, Some(child));
    assert_eq!(
        moved.workspace.requests[0].saved.revision,
        saved_revision.unwrap()
    );
    assert_ne!(
        moved.workspace.requests[0].saved.definition.name,
        "Unsaved edit"
    );
    assert_eq!(moved.desktop.value.open_requests, original_tabs);
    assert!(
        workspace.opened_request(request)?.is_dirty
            && workspace.opened_request(unrelated)?.is_dirty
    );
    assert!(
        workspace
            .move_saved_item(Member::Collection { id: b }, None, Some(child))
            .await
            .is_err()
    );
    assert!(
        workspace
            .move_saved_item(
                Member::Request { id: request },
                Some(child),
                Some(CollectionId::new())
            )
            .await
            .is_err()
    );
    assert!(
        workspace
            .move_saved_item(Member::Request { id: unrelated }, None, Some(a))
            .await
            .is_err()
    );
    workspace
        .move_saved_item(Member::Request { id: request }, Some(child), None)
        .await?;
    assert!(
        workspace
            .move_saved_item(Member::Request { id: request }, Some(child), Some(b))
            .await
            .is_err()
    );
    workspace
        .move_saved_item(Member::Request { id: request }, None, Some(child))
        .await?;

    let profile = RunProfile {
        id: RunProfileId::new(),
        name: "Preserve scope".into(),
        collection: a,
        request_ids: vec![request],
        environment: None,
        options: RunOptions::default(),
        rules: vec![],
        fixtures: vec![],
    };
    let current = workspace.run_profiles().await?;
    workspace
        .save_run_profile(profile, current.revision, None)
        .await?;
    assert!(
        workspace
            .move_saved_item(Member::Request { id: request }, Some(child), None)
            .await
            .is_err()
    );
    assert!(
        workspace
            .move_saved_item(Member::Collection { id: child }, Some(a), Some(b))
            .await
            .is_err()
    );
    workspace
        .move_saved_item(Member::Collection { id: a }, Some(b), None)
        .await?;

    let mut parent = None;
    for index in 0..MAX_COLLECTION_DEPTH - 1 {
        parent = Some(
            workspace
                .create_collection(parent, format!("Depth {index}"))
                .await?
                .value
                .id,
        );
    }
    assert!(
        workspace
            .move_saved_item(Member::Collection { id: a }, None, parent)
            .await
            .is_err()
    );
    owner.close().await;
    assert!(
        workspace
            .move_saved_item(Member::Collection { id: a }, None, Some(b))
            .await
            .is_err()
    );
    drop(workspace);
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace = DesktopWorkspace::load(workspace_id, Arc::new(owner.clone())).await?;
    let projection = workspace.projection().await?;
    assert_eq!(
        projection
            .workspace
            .collections
            .iter()
            .find(|c| c.value.id == a)
            .unwrap()
            .value
            .parent_id,
        None
    );
    assert_eq!(projection.workspace.requests[0].collection_id, Some(child));
    assert_eq!(
        projection.workspace.requests[0].saved.revision,
        saved_revision.unwrap()
    );
    assert_eq!(
        workspace.opened_request(request)?.definition.name,
        "Unsaved edit"
    );
    assert!(
        workspace.opened_request(request)?.is_dirty
            && workspace.opened_request(unrelated)?.is_dirty
    );
    assert_eq!(workspace.run_profiles().await?.profiles.len(), 1);
    owner.close().await;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: subtree/request moves, stable saved revisions and dirty tabs, tombstone reuse, stale-parent/cycle/depth/missing destination/unsaved/profile-scope rejection, unavailable storage, restart\n",
    )?;
    println!("PASS: catalog movement {}", directory.display());
    Ok(())
}
