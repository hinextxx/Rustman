//! Finite loopback peer for native authoring acceptance; no workspace shortcuts.
use async_graphql::{EmptyMutation, EmptySubscription, Object, Schema, SimpleObject};
use async_graphql_axum::GraphQL;
use axum::{Router, routing::{get, post_service}};
use rustman_application::schema_authoring;
use std::time::Duration;

struct Query;
#[derive(SimpleObject)]
struct User { name: String, details: Details }
#[derive(SimpleObject)]
struct Details { city: String }
#[Object]
impl Query {
    async fn user(&self, id: String) -> User {
        User { name: id, details: Details { city: "Shanghai".into() } }
    }
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let schema = Schema::build(Query, EmptyMutation, EmptySubscription).finish();
    let introspection = schema.execute(async_graphql::Request::new(r#"{
        __schema { queryType { name } types { name fields {
            name args { name defaultValue type { kind name ofType { kind name } } }
            type { kind name ofType { kind name } }
        } } }
    }"#)).await;
    let value = serde_json::to_value(introspection)?;
    let operation = schema_authoring::graphql_selected_operation(&value, "query / user", "details.city")?;
    let variables = schema_authoring::prepare_graphql_variables("{}", &operation.required_variables)?;
    assert!(variables.contains("null"));
    let request = async_graphql::Request::new(operation.source)
        .variables(async_graphql::Variables::from_json(serde_json::json!({"id":"reviewed"})))
        .operation_name("Rustman_query_user");
    let result = schema.execute(request).await;
    assert!(result.errors.is_empty());
    assert_eq!(result.data.into_json()?["user"]["details"]["city"], "Shanghai");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let directory = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("native-authoring-peer-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join("listener.txt"), format!("http://{}\npid={}\n", listener.local_addr()?, std::process::id()))?;
    println!("LISTEN http://{} GraphQL nested selection execution passed", listener.local_addr()?);
    let app = Router::new().route("/json", get(|| async {
        ([("content-type", "application/json")], r#"{"a/b":{"~key":[9007199254740993,1.2300e+20,"hello"]},"empty":{},"items":[{"name":"first"},{"name":"second"}]}"#)
    })).route("/graphql", post_service(GraphQL::new(schema)));
    axum::serve(listener, app).with_graceful_shutdown(async {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, () = tokio::time::sleep(Duration::from_secs(900)) => {} }
    }).await?;
    Ok(())
}
