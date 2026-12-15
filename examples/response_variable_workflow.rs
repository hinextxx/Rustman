//! Explicit assignment through real Turso with restart; no network or unit cases.
use anyhow::{Result, ensure};
use rustman_application::{
    catalog::EnvironmentChange,
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::request::{HttpDefinition, ProtocolDefinition, RequestDefinition},
    json_inspection::JsonDocument,
    response_variables::VariableDestination,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}

async fn qualify() -> Result<()> {
    let json = JsonDocument::parse(r#"{"large":18446744073709551615,"decimal":1.2300e-12,"string":"line\nvalue","enabled":true,"empty":null,"nested":{}}"#).map_err(anyhow::Error::msg)?;
    ensure!(json.scalar_value("/large").unwrap() == "18446744073709551615");
    ensure!(json.scalar_value("/decimal").unwrap() == "1.2300e-12");
    ensure!(json.scalar_value("/string").unwrap() == "line\nvalue");
    ensure!(
        json.scalar_value("/enabled").unwrap() == "true"
            && json.scalar_value("/empty").unwrap() == "null"
    );
    ensure!(json.scalar_value("/nested").is_err() && json.scalar_value("/missing").is_err());
    let large = JsonDocument::parse(&serde_json::to_string(&"x".repeat(16 * 1024 + 1))?)
        .map_err(anyhow::Error::msg)?;
    ensure!(large.scalar_value("").is_err());
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("response-variable-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut workspace = DesktopWorkspace::create(
            Arc::new(storage.clone()),
            "Response variable acceptance".into(),
        )
        .await?;
        let definition = RequestDefinition::new(
            "REST draft",
            ProtocolDefinition::Http(HttpDefinition {
                url: "http://127.0.0.1:9/not-sent".into(),
                ..Default::default()
            }),
        );
        let request = workspace.create_definition(definition.clone()).await?;
        workspace.save_request(request, None).await?;
        let environment = workspace
            .create_environment("Explicit destination".into())
            .await?
            .value
            .id;
        let draft = VariableDestination::RequestDraft(request);
        let env = VariableDestination::Environment(environment);
        let canceled = workspace
            .preview_variable_assignment(
                draft,
                "large".into(),
                json.scalar_value("/large").unwrap(),
            )
            .await?;
        ensure!(!canceled.replaces() && canceled.value_bytes() == 20);
        drop(canceled);
        ensure!(
            workspace.opened_request(request)?.definition == definition,
            "canceled preview must not edit the request"
        );
        let stale = workspace
            .preview_variable_assignment(draft, "large".into(), "stale".into())
            .await?;
        let plan = workspace
            .preview_variable_assignment(
                draft,
                "large".into(),
                json.scalar_value("/large").unwrap(),
            )
            .await?;
        workspace.apply_variable_assignment(plan).await?;
        ensure!(matches!(
            workspace.apply_variable_assignment(stale).await,
            Err(StorageError::Conflict)
        ));
        let projection = workspace.projection().await?;
        ensure!(
            projection
                .workspace
                .requests
                .iter()
                .find(|r| r.saved.request_id == request)
                .unwrap()
                .saved
                .definition
                == definition,
            "assignment must not Save the request"
        );
        let request_state = workspace.opened_request(request)?;
        ensure!(
            request_state.is_dirty
                && request_state.definition.variables[0].value == "18446744073709551615"
        );
        let canceled = workspace
            .preview_variable_assignment(
                env,
                "exact".into(),
                json.scalar_value("/decimal").unwrap(),
            )
            .await?;
        drop(canceled);
        ensure!(
            workspace.projection().await?.workspace.environments[0]
                .value
                .entries
                .is_empty()
        );
        let stale = workspace
            .preview_variable_assignment(env, "exact".into(), "stale".into())
            .await?;
        let plan = workspace
            .preview_variable_assignment(
                env,
                "exact".into(),
                json.scalar_value("/decimal").unwrap(),
            )
            .await?;
        workspace.apply_variable_assignment(plan).await?;
        ensure!(matches!(
            workspace.apply_variable_assignment(stale).await,
            Err(StorageError::Conflict)
        ));
        let entry = workspace.projection().await?.workspace.environments[0]
            .value
            .entries[0]
            .clone();
        workspace
            .change_environment(
                environment,
                EnvironmentChange::SetEnabled {
                    id: entry.id,
                    enabled: false,
                },
            )
            .await?;
        let plan = workspace
            .preview_variable_assignment(env, "exact".into(), "replacement".into())
            .await?;
        ensure!(plan.replaces() && !plan.enabled());
        workspace.apply_variable_assignment(plan).await?;
        ensure!(
            !workspace.projection().await?.workspace.environments[0]
                .value
                .entries[0]
                .enabled
        );
        ensure!(
            workspace
                .preview_variable_assignment(env, "{{ambiguous}}".into(), "v".into())
                .await
                .is_err()
        );
        let plan = workspace
            .preview_variable_assignment(env, "other".into(), "value".into())
            .await?;
        let mut other =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Other workspace".into()).await?;
        ensure!(other.apply_variable_assignment(plan).await.is_err());
        ensure!(
            workspace.projection().await?.workspace.environments[0]
                .value
                .entries
                .len()
                == 1
        );
        Ok::<_, anyhow::Error>((workspace.workspace_id(), request, environment))
    }
    .await;
    storage.close().await;
    let (id, request, environment) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(id, Arc::new(storage.clone())).await?;
        let draft = workspace.opened_request(request)?;
        ensure!(draft.is_dirty && draft.definition.variables[0].value == "18446744073709551615");
        let projection = workspace.projection().await?;
        let saved = projection
            .workspace
            .requests
            .iter()
            .find(|r| r.saved.request_id == request)
            .unwrap();
        ensure!(
            saved.saved.definition.variables.is_empty(),
            "restart keeps explicit Save semantics"
        );
        let env = projection
            .workspace
            .environments
            .iter()
            .find(|env| env.value.id == environment)
            .unwrap();
        ensure!(env.value.entries[0].value == "replacement" && !env.value.entries[0].enabled);
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!("Response variable acceptance passed: {}", root.display());
    Ok(())
}
