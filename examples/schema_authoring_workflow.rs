//! Offline upstream parser/descriptor integration, never a network call.
use anyhow::{Result, ensure};
use rustman_application::{grpc::GrpcService, protocol::grpc::ProtoSource, schema_authoring::*};
use rustman_network::grpc::GrpcClient;
use serde_json::json;
#[path = "support/schema_capacity.rs"]
mod capacity;
#[tokio::main]
async fn main() -> Result<()> {
    let schema = json!({"data":{"__schema":{"queryType":{"name":"Query"},"types":[{"name":"Query","fields":[
        {"name":"hello","args":[],"type":{"kind":"SCALAR","name":"String"}},
        {"name":"device","args":[{"name":"id","defaultValue":null,"type":{"kind":"NON_NULL","ofType":{"kind":"SCALAR","name":"ID"}}}],"type":{"kind":"OBJECT","name":"Device"}}
    ]}]}}});
    let operations = graphql_root_operations(&schema).map_err(anyhow::Error::msg)?;
    ensure!(
        operations.len() == 2
            && operations[1].source.contains("__typename")
            && operations[1].required_variables == ["$id: ID!"]
    );
    let first = append_graphql_operation("", &operations[0].source).map_err(anyhow::Error::msg)?;
    let both =
        append_graphql_operation(&first, &operations[1].source).map_err(anyhow::Error::msg)?;
    ensure!(both.starts_with(&first));
    ensure!(append_graphql_operation(&both, &operations[0].source).is_err());
    ensure!(append_graphql_operation("{ hello }", &operations[1].source).is_err());
    ensure!(append_graphql_operation("broken {", &operations[1].source).is_err());
    ensure!(validate_graphql_syntax(&both).is_ok() && validate_graphql_syntax("query {").is_err());
    let service = GrpcService::new(GrpcClient::new(tokio::runtime::Handle::current()));
    let schema = service
        .import(vec![ProtoSource {
            name: "authoring.proto".into(),
            content: r#"syntax = "proto3";
        package qualification;
        message Input { uint64 exact = 1; string name = 2; repeated string tags = 3; }
        service Service { rpc Echo(Input) returns (Input); }"#
                .into(),
        }])
        .await?;
    let path = "/qualification.Service/Echo";
    let template = service.template(&schema, path)?;
    let original = "{\n  \"exact\": \"18446744073709551615\"\n}\n";
    let next = insert_json_field(original, &template, "name").map_err(anyhow::Error::msg)?;
    ensure!(next.starts_with(&original[..original.rfind('}').unwrap()]) && next.ends_with("}\n"));
    service.validate_message(&schema, path, &next)?;
    ensure!(insert_json_field(&next, &template, "name").is_err());
    ensure!(insert_json_field("{\"exact\":1,\"exact\":2}", &template, "name").is_err());
    ensure!(insert_json_field("[]", &template, "name").is_err());
    ensure!(insert_json_field("{}", &template, "missing").is_err());
    ensure!(
        service
            .validate_message(&schema, path, "{\"unknown\":true}")
            .is_err()
    );
    ensure!(
        service
            .validate_message(&schema, path, "{\"exact\":-1}")
            .is_err()
    );
    let exact = insert_json_field(
        "{\"x\":18446744073709551615,\"d\":1.2300e-12}",
        "{\"a\":true}",
        "a",
    )
    .map_err(anyhow::Error::msg)?;
    ensure!(exact.contains("18446744073709551615") && exact.contains("1.2300e-12"));
    capacity::measure(&service).await?;
    service.shutdown().await?;
    println!(
        "PASS GraphQL append/collision/anonymous guards, upstream syntax, protox descriptors, exact nonoverwriting JSON insertion, prost-reflect validation; no endpoint contacted"
    );
    Ok(())
}
