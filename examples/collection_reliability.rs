//! Finite process acceptance against the real default-dev storage worker.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        catalog::Member,
        request::{
            HttpBody, HttpDefinition, ProtocolDefinition, RequestDefinition, WebSocketDefinition,
        },
    },
    http_defaults::{CollectionHttpDefaults, DefaultsMode, RequestHttpDefaults},
    payload_examples::PayloadExample,
    requests::{AuthoredRow, RequestAuthoring, RequestTable},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("collection-reliability-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut ws =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Collection acceptance".into())
                .await?;
        let collection = ws.create_collection(None, "Parent".into()).await?.value.id;
        let child = ws
            .create_collection(Some(collection), "Child".into())
            .await?
            .value
            .id;
        let request = ws.create_http_request().await?;
        let open = ws.opened_request(request)?;
        let mut definition = open.definition;
        definition.name = "Authored HTTP".into();
        let mut authoring = RequestAuthoring::default();
        authoring.apply_rows(
            &mut definition,
            RequestTable::Headers,
            vec![AuthoredRow {
                enabled: false,
                key: "X-Review".into(),
                value: "value".into(),
                description: "Preserve this description".into(),
            }],
        )?;
        ws.edit_authored_request(request, open.edit_revision, definition, authoring.clone())
            .await?;
        ws.save_request(request, Some(child)).await?;
        let websocket = ws
            .create_definition(RequestDefinition::new(
                "WebSocket",
                ProtocolDefinition::Websocket(WebSocketDefinition::default()),
            ))
            .await?;
        ws.save_request(websocket, Some(collection)).await?;
        ws.payload_examples()
            .replace(
                request,
                None,
                vec![PayloadExample {
                    name: "Manual payload".into(),
                    body: HttpBody::Text {
                        content: "example".into(),
                        media_type: Some("text/plain".into()),
                    },
                }],
            )
            .await?;
        let mut defaults = ws.http_defaults().load().await?;
        defaults.configuration.collections.insert(
            collection,
            CollectionHttpDefaults {
                origin: "http://127.0.0.1:8000".into(),
                headers: vec![],
                authentication: None,
            },
        );
        defaults.configuration.requests.insert(
            request,
            RequestHttpDefaults {
                headers: DefaultsMode::Inherit,
                authentication: DefaultsMode::Disabled,
            },
        );
        ws.http_defaults().save(&defaults).await?;
        let before = ws.projection().await?;
        let duplicate = ws.duplicate_collection_tree(collection, None).await?;
        let copied = ws.projection().await?;
        ensure!(copied.workspace.collections.len() == before.workspace.collections.len() + 2);
        ensure!(
            copied.open_requests.len() == before.open_requests.len(),
            "Copies must remain inactive"
        );
        let copied_http = copied
            .workspace
            .requests
            .iter()
            .find(|r| {
                duplicate.request_ids.contains(&r.saved.request_id)
                    && r.saved.definition.name == "Authored HTTP"
            })
            .unwrap()
            .saved
            .request_id;
        ws.open_request(copied_http).await?;
        ensure!(ws.request_authoring(copied_http)? == authoring);
        ensure!(ws.payload_examples().load(copied_http).await?.entries.len() == 1);
        ensure!(
            ws.http_defaults().load().await?.configuration.requests[&copied_http].headers
                == DefaultsMode::Inherit
        );

        let stale = ws
            .prepare_catalog_delete(Member::Collection {
                id: duplicate.root_id,
            })
            .await?;
        ws.rename_collection(duplicate.root_id, "Changed after review".into())
            .await?;
        ensure!(matches!(
            ws.apply_catalog_delete(stale).await,
            Err(StorageError::Conflict)
        ));
        ensure!(ws.opened_request(copied_http).is_ok());
        ensure!(ws.payload_examples().load(copied_http).await?.entries.len() == 1);
        let stale = ws
            .prepare_catalog_delete(Member::Request { id: copied_http })
            .await?;
        let open = ws.opened_request(copied_http)?;
        let mut dirty = open.definition;
        dirty.name = "Unsaved copy".into();
        ws.edit_request(copied_http, open.edit_revision, dirty)
            .await?;
        ensure!(matches!(
            ws.apply_catalog_delete(stale).await,
            Err(StorageError::Conflict)
        ));
        let reviewed = ws
            .prepare_catalog_delete(Member::Collection {
                id: duplicate.root_id,
            })
            .await?;
        ensure!(reviewed.summary().unsaved_requests == 1);
        ensure!(reviewed.summary().recovery_drafts == 1);
        ws.apply_catalog_delete(reviewed).await?;
        let after = ws.projection().await?;
        ensure!(after.workspace.collections.len() == 2 && after.workspace.requests.len() == 2);
        ensure!(
            after
                .workspace
                .recovery_drafts
                .iter()
                .all(|r| !duplicate.request_ids.contains(&r.request_id))
        );
        ensure!(ws.opened_request(copied_http).is_err());
        ensure!(
            !ws.http_defaults()
                .load()
                .await?
                .configuration
                .requests
                .contains_key(&copied_http)
        );

        let large = ws
            .create_collection(None, "Capacity fixture".into())
            .await?
            .value
            .id;
        for index in 0..3 {
            let definition = RequestDefinition::new(
                format!("Large {index}"),
                ProtocolDefinition::Http(HttpDefinition {
                    body: HttpBody::Text {
                        content: "x".repeat(1_500_000),
                        media_type: None,
                    },
                    ..Default::default()
                }),
            );
            let id = ws.create_definition(definition).await?;
            ws.save_request(id, Some(large)).await?;
        }
        let before = ws.projection().await?;
        ensure!(matches!(
            ws.duplicate_collection_tree(large, None).await,
            Err(StorageError::InvalidInput(_))
        ));
        let after = ws.projection().await?;
        ensure!(
            before.workspace.workspace.revision == after.workspace.workspace.revision,
            "Capacity failure must not commit anything"
        );
        ensure!(before.workspace.collections.len() == after.workspace.collections.len());
        ws.delete_collection_tree(large).await?;
        Ok::<_, anyhow::Error>((ws.workspace_id(), request, collection))
    }
    .await;
    storage.close().await;
    let (workspace, request, collection) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let ws = DesktopWorkspace::load(workspace, Arc::new(storage.clone())).await?;
        let projection = ws.projection().await?;
        ensure!(
            projection.workspace.collections.len() == 2 && projection.workspace.requests.len() == 2
        );
        ensure!(ws.payload_examples().load(request).await?.entries.len() == 1);
        ensure!(
            ws.http_defaults()
                .load()
                .await?
                .configuration
                .collections
                .contains_key(&collection)
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!(
        "Collection reliability acceptance passed: {}",
        root.display()
    );
    Ok(())
}
