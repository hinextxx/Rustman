//! Explicit draft reuse against production storage; no execution adapter is constructed.
#[path = "support/populated_requests.rs"]
mod populated;
use rustman_application::{
    catalog::EnvironmentChange,
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        EnvironmentEntryId, ExecutionId, WorkspaceId,
        authentication::{ApiKeyAuth, SessionAuthorization},
        history::{HistoryEntry, HistoryOrigin},
        request::{Authorization, ProtocolDefinition, RequestDefinition},
    },
    environment::DynamicValues,
    history::{HistoryFilter, HistoryRepository},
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
    let root = PathBuf::from(args.next().ok_or("missing artifact root")?).canonicalize()?;
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Usage: history_reuse STORAGED ARTIFACTS".into());
    }
    let directory = root.join(format!("history-reuse-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let mut desktop =
        DesktopWorkspace::create(Arc::new(owner.clone()), "History reuse".into()).await?;
    let workspace = desktop.workspace_id();
    let repository = HistoryRepository::new(workspace, Arc::new(owner.clone()));
    let dirty = desktop
        .create_definition(RequestDefinition::new(
            "Unrelated unsaved draft",
            ProtocolDefinition::Http(Default::default()),
        ))
        .await?;
    let original = desktop.opened_request(dirty)?;
    let mut reused = Vec::new();
    for (index, (label, protocol)) in populated::protocols().into_iter().enumerate() {
        let mut definition = RequestDefinition::new(format!("Archived {label}"), protocol);
        let mut credential = None;
        if let ProtocolDefinition::Http(http) = &mut definition.protocol {
            let config = ApiKeyAuth::default();
            credential = Some(config.credential);
            http.auth = Authorization::ApiKey(config);
        } else if let Some(security) = definition.protocol.http_security_mut() {
            let config = ApiKeyAuth::default();
            credential = Some(config.credential);
            security.authentication = Some(SessionAuthorization::ApiKey(config));
        }
        let entry = HistoryEntry {
            id: ExecutionId::new(),
            workspace_id: workspace,
            created_at_ms: index as i64,
            starred: false,
            request: definition.clone(),
            status_text: None,
            duration_text: None,
            origin: HistoryOrigin::Native,
        };
        let revision = desktop.insert_history(&entry).await?;
        let id = desktop.reuse_history(entry.id, revision).await?;
        assert_ne!(id, dirty);
        let opened = desktop.opened_request(id)?;
        assert!(opened.is_dirty && opened.saved_revision.is_none());
        assert_eq!(desktop.opened_request(dirty)?, original);
        if let Some(previous) = credential {
            let next = opened
                .definition
                .protocol
                .session_authorization()
                .ok_or("missing session auth")?
                .credential();
            assert_ne!(previous, next);
        } else {
            assert_eq!(opened.definition, definition);
        }
        assert_eq!(
            repository.get(entry.id).await?.unwrap().value.request,
            definition
        );
        desktop.save_request(id, None).await?;
        reused.push((id, desktop.opened_request(id)?.definition));
        repository.set_starred(entry.id, revision, true).await?;
        assert!(matches!(
            desktop.reuse_history(entry.id, revision).await,
            Err(StorageError::Conflict)
        ));
    }
    let summaries = repository
        .summaries(&HistoryFilter::default(), None)
        .await?;
    assert_eq!(summaries.total as usize, reused.len());
    assert_eq!(summaries.items.len(), reused.len());
    let environment = desktop
        .create_environment("Current environment".into())
        .await?;
    let variable = EnvironmentEntryId::new();
    desktop
        .change_environment(
            environment.value.id,
            EnvironmentChange::AddEntry {
                id: variable,
                key: "endpoint".into(),
                value: "http://old.invalid".into(),
            },
        )
        .await?;
    desktop
        .select_environment(Some(environment.value.id))
        .await?;
    let mut definition = RequestDefinition::empty_http();
    if let ProtocolDefinition::Http(http) = &mut definition.protocol {
        http.url = "{{endpoint}}/reused".into();
    }
    let entry = HistoryEntry {
        id: ExecutionId::new(),
        workspace_id: workspace,
        created_at_ms: 10_000,
        starred: false,
        request: definition,
        status_text: None,
        duration_text: None,
        origin: HistoryOrigin::Native,
    };
    let revision = desktop.insert_history(&entry).await?;
    desktop
        .change_environment(
            environment.value.id,
            EnvironmentChange::SetValue {
                id: variable,
                value: "http://current.invalid".into(),
            },
        )
        .await?;
    let id = desktop.reuse_history(entry.id, revision).await?;
    let opened = desktop.opened_request(id)?;
    let ProtocolDefinition::Http(http) = &opened.definition.protocol else {
        return Err("expected HTTP draft".into());
    };
    assert_eq!(http.url, "{{endpoint}}/reused");
    let context = desktop
        .capture_environment(DynamicValues {
            now: String::new(),
            timestamp: String::new(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        })
        .await?;
    assert_eq!(context.resolve(&http.url)?, "http://current.invalid/reused");
    drop(desktop);
    drop(repository);
    owner.close().await;
    let owner =
        TursoStorageClient::connect_existing(&executable, &database, StorageLimits::default())
            .await?;
    let desktop = DesktopWorkspace::load(workspace, Arc::new(owner.clone())).await?;
    assert_eq!(
        desktop.opened_request(dirty)?.definition,
        original.definition
    );
    assert!(desktop.opened_request(dirty)?.is_dirty);
    assert_eq!(desktop.opened_request(id)?.definition, opened.definition);
    for (id, definition) in &reused {
        assert_eq!(&desktop.opened_request(*id)?.definition, definition);
    }
    owner.close().await;
    let evidence = serde_json::json!({"protocol_drafts":reused.len(),"distinct_identities":true,"unrelated_dirty_draft_preserved":true,
        "history_unchanged":true,"session_credentials_rotated":true,"stale_revision_rejected":true,"current_environment_on_later_preparation":true,
        "saved_and_unsaved_restart":true,"scope":"Internal storage and application qualification; no protocol traffic"});
    std::fs::write(
        directory.join("evidence.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{evidence}\nEvidence: {}", directory.display());
    Ok(())
}
