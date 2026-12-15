//! Finite default-dev acceptance using the real storage worker and HTTP adapter.
use anyhow::{ensure, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{request::*, ExecutionId},
    environment::DynamicValues,
    exchange::{ConflictPolicy, CredentialPolicy},
    http_execution::{execute_http_request, HttpExecutionRequest, HttpOutcome},
    preparation::PreparationOptions,
    requests::{table_exchange, AuthoredRow, RequestAuthoring, RequestTable},
};
use rustman_infrastructure::{
    artifact::TokioArtifactReader,
    script::ScriptWorkerClient,
    storage::{StorageLimits, TursoStorageClient},
};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use rustman_runner_host::CookieHttpTransport;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("request-authoring-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug");
    let worker = target.join("rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Authoring acceptance".into())
                .await?;
        let collection = workspace
            .create_collection(None, "Documented requests".into())
            .await?
            .value
            .id;
        let collection_text = "# Collection\r\nPRIVATE_COLLECTION_NOTE\nManual setup only.\n";
        let initial = workspace.collection_notes().load(collection).await?;
        ensure!(initial.revision.is_none() && initial.text.is_empty());
        let saved_notes = workspace.collection_notes().save(collection, initial.revision, collection_text.into()).await?;
        ensure!(workspace.collection_notes().save(collection, initial.revision, "stale".into()).await.is_err());
        ensure!(workspace.collection_notes().load(collection).await?.text == collection_text);
        let cleared = workspace.collection_notes().save(collection, saved_notes.revision, String::new()).await?;
        ensure!(cleared.text.is_empty());
        workspace.collection_notes().save(collection, cleared.revision, collection_text.into()).await?;
        let (sent, mut received) = tokio::sync::mpsc::channel(1);
        let server = LocalHttpServer::spawn(1, move |_, bytes| {
            sent.try_send(bytes.to_vec()).expect("one bounded request");
            LocalHttpResponse::json("{\"accepted\":true}")
        })
        .await;
        let request = workspace
            .create_definition(RequestDefinition::new(
                "Described GET",
                ProtocolDefinition::Http(HttpDefinition {
                    url: server.url("/inspect"),
                    ..Default::default()
                }),
            ))
            .await?;
        let mut definition = workspace.opened_request(request)?.definition;
        let mut authoring = RequestAuthoring::default();
        let documentation = "# Purpose\r\nPRIVATE_NOTE_MARKER\n![remote](https://invalid.example/no-fetch)\n<script>never_execute()</script>\n";
        authoring.set_notes(documentation.into())?;
        let before = authoring.clone();
        ensure!(authoring.set_notes("x".repeat(rustman_application::notes::MAX_NOTE_BYTES + 1)).is_err());
        ensure!(authoring.set_notes("invalid\0note".into()).is_err());
        ensure!(authoring == before);
        let row = |key: &str, value: &str, enabled: bool, description: &str| AuthoredRow {
            key: key.into(),
            value: value.into(),
            enabled,
            description: description.into(),
        };
        let table_rows = vec![
            row("duplicate", " first ", true, "comma, quote\" and tab\t"),
            row("duplicate", "line one\r\nline two\nlast", false, "multiline\r\nnote"),
            row("", "", true, ""),
            row("", "", false, "empty disabled row"),
        ];
        for delimiter in [b',', b'\t'] {
            let encoded = table_exchange::encode(&table_rows, delimiter).map_err(anyhow::Error::msg)?;
            let decoded = table_exchange::parse(&encoded, delimiter).map_err(anyhow::Error::msg)?;
            ensure!(decoded == table_rows, "delimited table must round-trip exactly");
            std::fs::write(root.join(if delimiter == b',' { "request-table.csv" } else { "request-table.tsv" }), encoded)?;
        }
        for invalid in ["key,value,enabled\na,b,maybe\n", "key,value\na,b,c\n", "key,key\na,b\n"] {
            ensure!(table_exchange::parse(invalid, b',').is_err());
        }
        authoring.apply_rows(
            &mut definition,
            RequestTable::Parameters,
            vec![
                row("tag", "one", true, "first duplicate"),
                row("tag", "", true, "second duplicate"),
                row("omitted", "value", false, "disabled note"),
            ],
        )?;
        authoring.apply_rows(
            &mut definition,
            RequestTable::Headers,
            vec![row(
                "x-fixture",
                "present",
                true,
                "PRIVATE_DESCRIPTION_MARKER",
            )],
        )?;
        authoring.apply_rows(
            &mut definition,
            RequestTable::Variables,
            table_rows,
        )?;
        let revision = workspace.opened_request(request)?.edit_revision;
        workspace
            .edit_authored_request(request, revision, definition.clone(), authoring.clone())
            .await?;
        ensure!(workspace.opened_request(request)?.is_dirty);
        workspace.reload().await?;
        ensure!(
            workspace.request_authoring(request)? == authoring,
            "recovery must retain notes"
        );
        workspace.save_request(request, Some(collection)).await?;
        ensure!(!workspace.opened_request(request)?.is_dirty);
        let duplicate = workspace
            .duplicate_request(request, Some(collection))
            .await?;
        ensure!(workspace.request_authoring(duplicate)? == authoring);
        let tree = workspace
            .duplicate_collection_tree(collection, None)
            .await?;
        for col in workspace.projection().await?.workspace.collections {
            ensure!(workspace.collection_notes().load(col.value.id).await?.text == collection_text);
        }
        for id in tree.request_ids {
            workspace.open_request(id).await?;
            ensure!(workspace.request_authoring(id)? == authoring);
        }
        let export = workspace
            .export_collections(CredentialPolicy::Include)
            .await?;
        ensure!(export.contains("PRIVATE_DESCRIPTION_MARKER") && export.contains("PRIVATE_NOTE_MARKER"));
        let destination = workspace.create_collection(None, "Moved documentation".into()).await?.value.id;
        workspace.move_saved_item(rustman_application::domain::catalog::Member::Request { id: request }, Some(collection), Some(destination)).await?;
        ensure!(workspace.request_authoring(request)? == authoring);
        workspace.move_saved_item(rustman_application::domain::catalog::Member::Collection { id: tree.root_id }, None, Some(destination)).await?;
        workspace.rename_collection(tree.root_id, "Renamed documented tree".into()).await?;
        ensure!(workspace.collection_notes().load(tree.root_id).await?.text == collection_text);
        let mut imported =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Authoring import".into()).await?;
        let plan = imported
            .preview_collection_import(&export, ConflictPolicy::Reject)
            .await?;
        imported.import_collections(plan).await?;
        for col in imported.projection().await?.workspace.collections {
            ensure!(imported.collection_notes().load(col.value.id).await?.text == collection_text);
        }
        ensure!(imported.collection_notes().load(collection).await.is_err(), "foreign collection rejected");
        for saved in imported.projection().await?.workspace.requests {
            imported.open_request(saved.saved.request_id).await?;
            ensure!(imported.request_authoring(saved.saved.request_id)? == authoring);
        }
        let mut malformed: serde_json::Value = serde_json::from_str(&export)?;
        malformed["http_defaults"]["authoring"][0][1]["tables"]["headers"] =
            serde_json::json!(["one", "extra"]);
        ensure!(imported
            .preview_collection_import(
                &serde_json::to_string(&malformed)?,
                ConflictPolicy::ImportAsCopies
            )
            .await
            .is_err());
        let completion = execute_http_request(
            HttpExecutionRequest {
                request_id: request,
                execution_id: ExecutionId::new(),
                definition: definition.clone(),
                environment: None,
                dynamic: DynamicValues {
                    now: String::new(),
                    timestamp: String::new(),
                    uuid_v4: String::new(),
                    uuid_v7: String::new(),
                },
                script_executor: Arc::new(ScriptWorkerClient::new(
                    target.join("rustman-script-worker"),
                )),
                preparation_options: PreparationOptions::default(),
                cancellation: CancellationToken::new(),
            },
            &TokioArtifactReader,
            &CookieHttpTransport(Default::default()),
        )
        .await;
        ensure!(
            matches!(completion.outcome, HttpOutcome::Completed),
            "{}",
            completion.outcome.message()
        );
        let wire = String::from_utf8(
            received
                .recv()
                .await
                .ok_or_else(|| anyhow::anyhow!("missing wire capture"))?,
        )?;
        ensure!(
            wire.contains("tag=one&tag=")
                && !wire.contains("omitted")
                && !wire.contains("PRIVATE_DESCRIPTION_MARKER")
                && !wire.contains("PRIVATE_NOTE_MARKER")
        );
        server.finish().await;
        // Metadata-only edits are dirty, and discard restores the saved baseline.
        let mut changed = authoring.clone();
        changed.set_descriptions(RequestTable::Headers, vec!["updated description".into()]);
        workspace
            .edit_authored_request(
                request,
                workspace.opened_request(request)?.edit_revision,
                definition,
                changed,
            )
            .await?;
        ensure!(workspace.opened_request(request)?.is_dirty);
        workspace.discard_request_changes(request).await?;
        workspace.open_request(request).await?;
        ensure!(workspace.request_authoring(request)? == authoring);
        let prior_revision = workspace.opened_request(request)?.edit_revision;
        workspace.edit_request_notes(request, prior_revision, "# Unsaved recovery documentation".into()).await?;
        ensure!(workspace.edit_request_notes(request, prior_revision, "stale replacement".into()).await.is_err());
        ensure!(workspace.opened_request(request)?.is_dirty);
        workspace.reload().await?;
        ensure!(workspace.request_authoring(request)?.notes() == "# Unsaved recovery documentation");
        workspace.discard_request_changes(request).await?;
        workspace.open_request(request).await?;
        ensure!(workspace.request_authoring(request)? == authoring);
        let empty = workspace.create_collection(None, "Notes deletion scope".into()).await?.value.id;
        workspace.collection_notes().save(empty, None, "to be removed".into()).await?;
        let stale_delete = workspace.prepare_catalog_delete(rustman_application::domain::catalog::Member::Collection { id: empty }).await?;
        let notes = workspace.collection_notes().load(empty).await?;
        workspace.collection_notes().save(empty, notes.revision, "changed after review".into()).await?;
        ensure!(workspace.apply_catalog_delete(stale_delete).await.is_err());
        ensure!(workspace.collection_notes().load(empty).await?.text == "changed after review");
        workspace.delete_collection_tree(empty).await?;
        ensure!(workspace.collection_notes().load(empty).await.is_err());
        let capture = rustman_application::workspace_backup::WorkspaceCapture::capture(
            Arc::new(storage.clone()), workspace.workspace_id(), Default::default(), None,
        ).await?;
        let archive = capture.encode_archive(rustman_application::workspace_backup::ArchivePolicy::Plaintext)?;
        ensure!(archive.contains("PRIVATE_COLLECTION_NOTE") && archive.contains("PRIVATE_NOTE_MARKER"));
        rustman_application::workspace_backup::ArchiveInspection::parse(&archive, None).await?;
        std::fs::write(root.join("notes-archive.json"), archive)?;
        let variables = workspace.opened_request(request)?.definition.variables;
        Ok::<_, anyhow::Error>((workspace.workspace_id(), request, authoring, variables, collection))
    }
    .await;
    storage.close().await;
    let (workspace_id, request, expected, variables, collection) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(workspace_id, Arc::new(storage.clone())).await?;
        ensure!(workspace.request_authoring(request)? == expected);
        ensure!(workspace.opened_request(request)?.definition.variables == variables);
        ensure!(!workspace.opened_request(request)?.is_dirty);
        ensure!(workspace.collection_notes().load(collection).await?.text.contains("PRIVATE_COLLECTION_NOTE"));
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!("Request authoring acceptance passed: {}", root.display());
    Ok(())
}
