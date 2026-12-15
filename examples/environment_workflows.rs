//! Finite default-dev environment authoring qualification against the real storage worker.
use anyhow::{ensure, Result};
use rustman_application::{
    desktop_workspace::DesktopWorkspace, documents::StorageError, domain::EnvironmentId,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("environment-workflows-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Environment authoring".into())
                .await?;
        let saved = workspace.create_environment("Local".into()).await?;
        let environment: EnvironmentId = saved.value.id;
        let mut draft = workspace.environment_draft(environment).await?;
        let first = draft.add().map_err(anyhow::Error::msg)?;
        draft
            .edit(
                first,
                Some("BASE_URL".into()),
                Some(" http://127.0.0.1:12345/ ".into()),
                Some(true),
            )
            .map_err(anyhow::Error::msg)?;
        let second = draft.add().map_err(anyhow::Error::msg)?;
        draft
            .edit(
                second,
                Some("MULTILINE".into()),
                Some("first\r\nsecond\nthird\tlast".into()),
                Some(false),
            )
            .map_err(anyhow::Error::msg)?;
        ensure!(draft.is_dirty());
        ensure!(
            workspace
                .environment_draft(environment)
                .await?
                .environment()
                .entries
                .is_empty(),
            "Draft edits must not persist before Save"
        );
        draft.move_row(second, -1).map_err(anyhow::Error::msg)?;
        ensure!(draft.environment().entries[0].id == second);
        draft.move_row(second, 1).map_err(anyhow::Error::msg)?;
        draft.validate().map_err(anyhow::Error::msg)?;
        let saved = workspace.save_environment_draft(&draft).await?;
        let stale = draft.clone();
        let mut draft = rustman_application::environment::editor::EnvironmentDraft::new(saved);
        ensure!(!draft.is_dirty());
        draft
            .edit(first, None, Some("changed".into()), None)
            .map_err(anyhow::Error::msg)?;
        ensure!(draft.is_dirty());
        draft.discard();
        ensure!(!draft.is_dirty());
        ensure!(draft.environment().entries[0].value == " http://127.0.0.1:12345/ ");
        ensure!(
            matches!(
                workspace.save_environment_draft(&stale).await,
                Err(StorageError::Conflict)
            ),
            "A stale editor must not overwrite saved rows"
        );
        let mut invalid = draft.clone();
        invalid
            .edit(second, Some(" BASE_URL ".into()), None, None)
            .map_err(anyhow::Error::msg)?;
        ensure!(invalid.validate().is_err());
        ensure!(workspace.save_environment_draft(&invalid).await.is_err());
        invalid
            .edit(second, Some(" ".into()), None, None)
            .map_err(anyhow::Error::msg)?;
        ensure!(invalid.validate().is_err());
        let other =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Independent workspace".into())
                .await?;
        ensure!(other.save_environment_draft(&draft).await.is_err());
        for delimiter in [b',', b'\t'] {
            use rustman_application::environment::exchange;
            let encoded = exchange::encode(&draft.environment().entries, delimiter)
                .map_err(anyhow::Error::msg)?;
            let decoded = exchange::parse(&encoded, delimiter).map_err(anyhow::Error::msg)?;
            ensure!(decoded
                .iter()
                .zip(&draft.environment().entries)
                .all(|(a, b)| a.key == b.key && a.value == b.value && a.enabled == b.enabled));
            std::fs::write(
                root.join(if delimiter == b',' {
                    "environment.csv"
                } else {
                    "environment.tsv"
                }),
                encoded,
            )?;
            let mut imported = draft.clone();
            exchange::apply(&mut imported, &decoded, false).map_err(anyhow::Error::msg)?;
            ensure!(imported.environment().entries == decoded);
            let before = imported.environment().entries.clone();
            ensure!(
                exchange::apply(&mut imported, &decoded, true).is_err(),
                "Append must reject colliding keys atomically"
            );
            ensure!(imported.environment().entries == before);
        }
        use rustman_application::environment::exchange;
        for invalid in [
            "key,value,enabled\na,b,maybe\n",
            "key,value\na,b,c\n",
            "key,key\na,b\n",
            "key,value,description\na,b,unsupported\n",
        ] {
            ensure!(exchange::parse(invalid, b',').is_err());
        }
        for invalid in [
            "key,value\nBASE_URL,one\nBASE_URL,two\n",
            "key,value\n,blank\n",
        ] {
            let incoming = exchange::parse(invalid, b',').map_err(anyhow::Error::msg)?;
            let before = draft.environment().entries.clone();
            ensure!(exchange::apply(&mut draft, &incoming, false).is_err());
            ensure!(
                draft.environment().entries == before,
                "Invalid replacement must retain every old row"
            );
        }
        let appended = exchange::parse("key,value,enabled\nEMPTY,,false\n", b',')
            .map_err(anyhow::Error::msg)?;
        exchange::apply(&mut draft, &appended, true).map_err(anyhow::Error::msg)?;
        ensure!(draft
            .environment()
            .entries
            .last()
            .is_some_and(|row| row.value.is_empty() && !row.enabled));
        draft = rustman_application::environment::editor::EnvironmentDraft::new(
            workspace.save_environment_draft(&draft).await?,
        );
        let expected = draft.environment().entries.clone();
        let remove = draft.environment().entries[1].id;
        draft.remove(remove).map_err(anyhow::Error::msg)?;
        ensure!(draft.environment().entries.len() == expected.len() - 1);
        draft.discard();
        ensure!(draft.environment().entries == expected);
        qualify_inspection(draft.environment())?;
        Ok::<_, anyhow::Error>((workspace.workspace_id(), environment, expected))
    }
    .await;
    storage.close().await;
    let (workspace_id, environment, expected) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(workspace_id, Arc::new(storage.clone())).await?;
        let reopened = workspace.environment_draft(environment).await?;
        ensure!(reopened.environment().entries == expected);
        ensure!(!reopened.is_dirty());
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!("Environment workflow acceptance passed: {}", root.display());
    Ok(())
}

fn qualify_inspection(
    environment: &rustman_application::domain::catalog::Environment,
) -> Result<()> {
    use rustman_application::{
        domain::request::*,
        environment::{
            inspection::{self, TemplateField},
            DynamicValues,
        },
    };
    let variable = |key: &str, value: &str, enabled| InputRow {
        key: key.into(),
        value: value.into(),
        enabled,
    };
    let request = vec![
        variable("BASE_URL", "https://request.example", true),
        variable("BASE_URL", "https://shadowed.example", true),
        variable("TOKEN", "PRIVATE-ENVIRONMENT-VALUE", true),
        variable("LOOP", "{{LOOP}}", true),
        variable("DISABLED", "unused", false),
    ];
    let fields = vec![
        TemplateField {
            name: "Endpoint".into(),
            input: "{{BASE_URL}}/path?token={{TOKEN}}".into(),
        },
        TemplateField {
            name: "Missing field".into(),
            input: "{{DISABLED}}/{{MISSING}}".into(),
        },
        TemplateField {
            name: "Recursive field".into(),
            input: "{{LOOP}}".into(),
        },
    ];
    let dynamic = || DynamicValues {
        now: "now".into(),
        timestamp: "0".into(),
        uuid_v4: "uuid4".into(),
        uuid_v7: "uuid7".into(),
    };
    let report = inspection::inspect(&request, Some(environment), &fields, dynamic())
        .map_err(anyhow::Error::msg)?;
    ensure!(report.fields[0].issue.is_none());
    ensure!(report.fields[1]
        .issue
        .as_ref()
        .is_some_and(|issue| issue.contains("DISABLED")));
    ensure!(report.fields[2]
        .issue
        .as_ref()
        .is_some_and(|issue| issue.contains("Recursive")));
    ensure!(report
        .definitions
        .iter()
        .any(|row| row.name == "BASE_URL" && row.scope == "Request" && row.state == "Effective"));
    ensure!(report.definitions.iter().any(|row| row.name == "BASE_URL"
        && row.scope == "Environment"
        && row.state == "Shadowed"));
    ensure!(report
        .definitions
        .iter()
        .any(|row| row.name == "DISABLED" && row.state == "Disabled"));
    ensure!(!format!("{report:?}").contains("PRIVATE-ENVIRONMENT-VALUE"));
    let only_environment = inspection::inspect(&[], Some(environment), &fields[..1], dynamic())
        .map_err(anyhow::Error::msg)?;
    ensure!(
        only_environment.fields[0].issue.is_some(),
        "Missing request token must stay missing"
    );
    for protocol in [
        ProtocolDefinition::Http(HttpDefinition {
            url: "{{BASE_URL}}".into(),
            body: HttpBody::File {
                path: "{{FILE}}".into(),
            },
            scripts: Scripts {
                before: Some("throw new Error('not executed')".into()),
                after: None,
            },
            ..Default::default()
        }),
        ProtocolDefinition::Graphql(GraphqlDefinition {
            url: "{{BASE_URL}}".into(),
            query: "query { {{FIELD}} }".into(),
            variables: "{\"id\":\"{{ID}}\"}".into(),
            ..Default::default()
        }),
        ProtocolDefinition::Grpc(GrpcDefinition {
            endpoint: "{{BASE_URL}}".into(),
            message: "{\"name\":\"{{NAME}}\"}".into(),
            ..Default::default()
        }),
    ] {
        let definition = RequestDefinition::new("Inspection fixture", protocol);
        let before = definition.clone();
        let fields = inspection::request_fields(&definition);
        ensure!(!fields.is_empty());
        ensure!(fields
            .iter()
            .all(|field| !field.input.contains("not executed")));
        inspection::inspect(&request, Some(environment), &fields, dynamic())
            .map_err(anyhow::Error::msg)?;
        ensure!(definition == before);
    }
    Ok(())
}
