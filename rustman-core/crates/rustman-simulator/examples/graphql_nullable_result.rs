//! Minimal unchanged async-graphql nullable-error qualification; no server or unit harness.
use async_graphql::{EmptyMutation, EmptySubscription, Object, Result, Schema};
struct Query;
#[Object]
impl Query {
    async fn sibling(&self) -> &str { "retained" }
    async fn outer_result(&self) -> Result<Option<String>> { Err("outer result".into()) }
    async fn outer_option(&self) -> Option<Result<String>> { Some(Err("inner result".into())) }
}
#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let schema = Schema::build(Query, EmptyMutation, EmptySubscription).finish();
    let outer_result = schema.execute("{ sibling outerResult }").await;
    let outer_option = schema.execute("{ sibling outerOption }").await;
    let result = serde_json::to_value(&outer_option)?;
    assert_eq!(result["data"]["sibling"], "retained");
    assert!(result["data"]["outerOption"].is_null());
    assert_eq!(result["errors"][0]["path"], serde_json::json!(["outerOption"]));
    let root = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("graphql-nullable-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("evidence.json"), serde_json::to_vec_pretty(&serde_json::json!({
        "result_option": outer_result, "option_result": outer_option,
        "qualified_service_form": "Option<Result<String>>",
    }))?)?;
    println!("PASS: unchanged upstream nullable result qualification {}", root.display());
    Ok(())
}
