//! Real storage-process acceptance for bounded GraphQL/gRPC request examples.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::request::*,
    payload_examples::{OperationPayload, PayloadExample},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("operation-examples-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("storage"))?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let database = root.join("storage/workspace.db");
    let storage =
        TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Operation examples".into())
                .await?;
        let graphql = workspace
            .create_definition(RequestDefinition::new(
                "GraphQL example",
                ProtocolDefinition::Graphql(GraphqlDefinition::default()),
            ))
            .await?;
        let grpc = workspace
            .create_definition(RequestDefinition::new(
                "gRPC example",
                ProtocolDefinition::Grpc(GrpcDefinition {
                    method: "/fixture.Echo/Unary".into(),
                    ..Default::default()
                }),
            ))
            .await?;
        let rest = workspace.create_http_request().await?;
        for id in [graphql, grpc, rest] {
            workspace.save_request(id, None).await?;
        }
        let repository = workspace.operation_examples();
        let gql_body = OperationPayload::Graphql {
            query: "query Hello { hello }".into(),
            variables: "{}".into(),
            operation_name: "Hello".into(),
        };
        let grpc_body = OperationPayload::Grpc {
            method: "/fixture.Echo/Unary".into(),
            message: "{\"name\":\"Rustman\"}".into(),
        };
        for (id, body) in [(graphql, gql_body.clone()), (grpc, grpc_body.clone())] {
            let empty = repository.load(id).await?;
            let entry = PayloadExample {
                name: "Baseline".into(),
                body,
            };
            let saved = repository
                .replace(id, empty.revision, vec![entry.clone()])
                .await?;
            ensure!(saved.entries == vec![entry.clone()]);
            ensure!(
                repository
                    .replace(id, empty.revision, vec![entry.clone()])
                    .await
                    .is_err(),
                "stale revision"
            );
            ensure!(
                repository
                    .replace(id, saved.revision, vec![entry.clone(), entry])
                    .await
                    .is_err(),
                "duplicate names"
            );
        }
        ensure!(
            repository.load(rest).await.is_err(),
            "protocol owner rejection"
        );
        let gql_saved = repository.load(graphql).await?;
        ensure!(
            repository
                .replace(
                    graphql,
                    gql_saved.revision,
                    vec![PayloadExample {
                        name: "Wrong protocol".into(),
                        body: grpc_body.clone()
                    }]
                )
                .await
                .is_err()
        );
        ensure!(
            workspace.opened_request(graphql)?.definition.protocol
                == ProtocolDefinition::Graphql(GraphqlDefinition::default()),
            "store never edits or executes request"
        );
        workspace
            .payload_examples()
            .replace(
                rest,
                None,
                vec![PayloadExample {
                    name: "REST preserved".into(),
                    body: HttpBody::None,
                }],
            )
            .await?;
        Ok::<_, anyhow::Error>((
            workspace.workspace_id(),
            graphql,
            grpc,
            rest,
            gql_body,
            grpc_body,
        ))
    }
    .await;
    storage.close().await;
    let (workspace_id, graphql, grpc, rest, gql_body, grpc_body) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default()).await?;
    let result = async {
        let mut workspace = DesktopWorkspace::load(workspace_id, Arc::new(storage.clone())).await?;
        for (id, body) in [(graphql, gql_body), (grpc, grpc_body)] {
            ensure!(workspace.operation_examples().load(id).await?.entries[0].body == body);
        }
        ensure!(workspace.payload_examples().load(rest).await?.entries.len() == 1);
        let capture = workspace.capture_backup(Default::default(), None).await?;
        ensure!(capture.summary().requests == 3, "mixed example owners pass archive validation");
        workspace.delete_request(graphql).await?;
        ensure!(
            workspace.operation_examples().load(graphql).await.is_err(),
            "no orphan after delete"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    std::fs::write(
        root.join("receipt.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "result": "passed", "restart": true, "mixed_protocols": true,
            "stale_revision_rejected": true, "cross_protocol_rejected": true,
            "delete_owner": true, "network_operations": 0
        }))?,
    )?;
    println!("Operation examples passed: {}", root.display());
    Ok(())
}
