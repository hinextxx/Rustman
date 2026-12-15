//! Isolated process acceptance using the production Turso owner, without Runner.
use rustman_application::{
    catalog::EnvironmentChange,
    desktop_workspace::DesktopWorkspace,
    domain::{EnvironmentEntryId, RequestId, WorkspaceId, request::RequestDefinition},
    exchange::{CollectionExportScope, ConflictPolicy, CredentialPolicy},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("missing storage executable")?);
    let root = PathBuf::from(args.next().ok_or("missing isolated artifact root")?);
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err(
            "Usage: selective_exchange STORAGED ARTIFACTS".into(),
        );
    }
    let directory = root.join(format!("selective-exchange-{}", WorkspaceId::new()));
    std::fs::create_dir_all(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut source = DesktopWorkspace::create(Arc::new(owner.clone()), "Source".into()).await?;
    let root_id = source
        .create_collection(None, "Parent".into())
        .await?
        .value
        .id;
    let child = source
        .create_collection(Some(root_id), "Selected child".into())
        .await?
        .value
        .id;
    let sibling = source
        .create_collection(Some(root_id), "Excluded sibling".into())
        .await?
        .value
        .id;
    let mut definition = RequestDefinition::empty_http();
    definition.name = "Saved selected".into();
    let selected = source.create_definition(definition).await?;
    source.save_request(selected, Some(child)).await?;
    let mut definition = RequestDefinition::empty_http();
    definition.name = "Unrelated".into();
    let excluded = source.create_definition(definition).await?;
    source.save_request(excluded, Some(sibling)).await?;
    let environment = source
        .create_environment("Explicit environment".into())
        .await?
        .value
        .id;
    source
        .change_environment(
            environment,
            EnvironmentChange::AddEntry {
                id: EnvironmentEntryId::new(),
                key: "TOKEN".into(),
                value: "fixture-secret".into(),
            },
        )
        .await?;
    let mut draft = source.opened_request(selected)?;
    draft.definition.name = "Unsaved excluded edit".into();
    source
        .edit_request(selected, draft.edit_revision, draft.definition)
        .await?;

    let scope = CollectionExportScope::Selected {
        collections: vec![],
        requests: vec![selected],
        environments: vec![],
    };
    let frozen = source
        .prepare_collection_export(scope, CredentialPolicy::Include)
        .await?;
    assert_eq!(
        (
            frozen.preview.collections,
            frozen.preview.requests,
            frozen.preview.environments
        ),
        (2, 1, 0)
    );
    source.save_request(selected, Some(child)).await?;
    let content = frozen.into_content();
    assert!(content.contains("Saved selected"));
    assert!(
        !content.contains("Unsaved excluded edit")
            && !content.contains("Excluded sibling")
            && !content.contains("fixture-secret")
    );
    std::fs::write(directory.join("selection.json"), &content)?;

    let subtree = source
        .prepare_collection_export(
            CollectionExportScope::Selected {
                collections: vec![child],
                requests: vec![],
                environments: vec![environment],
            },
            CredentialPolicy::Exclude,
        )
        .await?;
    assert_eq!(
        (
            subtree.preview.collections,
            subtree.preview.requests,
            subtree.preview.environments
        ),
        (2, 1, 1)
    );
    assert!(!subtree.into_content().contains("fixture-secret"));
    assert!(
        source
            .prepare_collection_export(
                CollectionExportScope::Selected {
                    collections: vec![],
                    requests: vec![RequestId::new()],
                    environments: vec![],
                },
                CredentialPolicy::Exclude
            )
            .await
            .is_err()
    );
    assert!(
        source
            .prepare_collection_export(
                CollectionExportScope::Selected {
                    collections: vec![],
                    requests: vec![selected, selected],
                    environments: vec![],
                },
                CredentialPolicy::Exclude
            )
            .await
            .is_err()
    );
    let target = DesktopWorkspace::create(Arc::new(owner.clone()), "Imported".into()).await?;
    let target_id = target.workspace_id();
    let plan = target
        .preview_collection_import(&content, ConflictPolicy::Reject)
        .await?;
    target.import_collections(plan).await?;
    owner.close().await;
    drop(source);
    drop(target);
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let target = DesktopWorkspace::load(target_id, Arc::new(owner.clone())).await?;
    let projection = target.projection().await?;
    assert_eq!(projection.workspace.requests.len(), 1);
    assert_eq!(projection.workspace.collections.len(), 2);
    assert!(projection.workspace.environments.is_empty());
    assert_eq!(
        projection.workspace.requests[0].saved.definition.name,
        "Saved selected"
    );
    owner.close().await;
    println!(
        "Selective saved export, frozen scope, credential exclusion and import/restart passed: {}",
        directory.display()
    );
    Ok(())
}
