//! Offline capacity measurements through the production schema application port.
use anyhow::{ensure, Result};
use rustman_application::{
    grpc::GrpcService,
    protocol::grpc::{ProtoSource, MAX_GRPC_FILES, MAX_GRPC_METHODS, MAX_GRPC_SCHEMA_BYTES},
    schema_authoring::graphql_root_operations,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, time::Instant};

fn source(methods: usize) -> ProtoSource {
    let mut content = String::from("syntax = \"proto3\"; package capacity; message Payload {\n");
    for index in 1..=300 {
        content.push_str(&format!("string field_{index} = {index};\n"));
    }
    content.push_str("} service Service {\n");
    for index in 0..methods {
        content.push_str(&format!("rpc Method{index:03}(Payload) returns (Payload);\n"));
    }
    content.push_str("}\n");
    ProtoSource { name: "capacity.proto".into(), content }
}

fn timing(workload: &str, mut run: impl FnMut() -> Result<()>) -> Result<Value> {
    let mut samples = Vec::with_capacity(30);
    for index in 0..=30 {
        let start = Instant::now();
        run()?;
        let elapsed = u64::try_from(start.elapsed().as_micros())?;
        if index != 0 { samples.push(elapsed); }
    }
    Ok(json!({"workload": workload, "unit": "us", "samples": samples}))
}

pub async fn measure(service: &GrpcService) -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    ensure!(root.is_absolute() && root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?));
    let directory = root.join(format!("schema-capacity-{}", std::process::id()));
    fs::create_dir(&directory)?;
    let input = source(MAX_GRPC_METHODS);
    let schema = service.import(vec![input.clone()]).await?;
    ensure!(schema.methods.len() == MAX_GRPC_METHODS);
    let path = schema.methods.last().unwrap().path.clone();
    fs::write(directory.join("capacity.proto"), &input.content)?;
    fs::write(directory.join("capacity.bin"), &schema.descriptors)?;
    let mut records = Vec::new();
    records.push(timing("grpc_capacity_inspect", || {
        let inspected = service.inspect(&schema.descriptors)?;
        ensure!(inspected == schema);
        Ok(())
    })?);
    records.push(timing("grpc_capacity_describe", || {
        let detail = service.describe(&schema, &path)?;
        ensure!(detail.truncated && detail.fields.len() == 256);
        ensure!(detail.fields.iter().filter(|field| field.response).count() == 128);
        ensure!(detail.fields.iter().filter(|field| !field.response).count() == 128);
        ensure!(detail.fields.iter().any(|field| field.response && field.path == "field128"));
        ensure!(detail.input_type == "capacity.Payload" && detail.output_type == "capacity.Payload");
        Ok(())
    })?);
    records.push(timing("grpc_capacity_validate", || {
        service.validate_message(&schema, &path, r#"{"field300":"retained"}"#)?;
        Ok(())
    })?);
    ensure!(service.template(&schema, &path).is_err());
    ensure!(service.describe(&schema, "/capacity.Service/Missing").is_err());
    ensure!(service.validate_message(&schema, &path, r#"{"field301":"unknown"}"#).is_err());
    ensure!(service.import(vec![source(MAX_GRPC_METHODS + 1)]).await.is_err());
    ensure!(service.inspect(&vec![0; MAX_GRPC_SCHEMA_BYTES + 1]).is_err());
    let mut altered = schema.clone();
    altered.methods.clear();
    ensure!(service.describe(&altered, &path)?.truncated);
    altered.descriptors = vec![0; MAX_GRPC_SCHEMA_BYTES + 1];
    ensure!(service.describe(&altered, &path).is_err());
    ensure!(service.validate_message(&altered, &path, "{}").is_err());
    altered.descriptors = vec![0];
    ensure!(service.describe(&altered, &path).is_err());

    let files = (0..MAX_GRPC_FILES).map(|index| ProtoSource {
        name: format!("part{index}.proto"),
        content: format!("syntax = \"proto3\"; package capacity; message Part{index} {{ string text = 1; }}"),
    }).collect::<Vec<_>>();
    ensure!(service.import(files.clone()).await?.methods.is_empty());
    let mut too_many = files;
    too_many.push(ProtoSource { name: "extra.proto".into(), content: "syntax = \"proto3\";".into() });
    ensure!(service.import(too_many).await.is_err());

    let fields = (0..512).map(|index| json!({"name":format!("field{index}"), "args":[],
        "type":{"kind":"SCALAR","name":"String"}})).collect::<Vec<_>>();
    let mut graphql = json!({"data":{"__schema":{"queryType":{"name":"Query"},
        "types":[{"name":"Query","fields":fields}]}}});
    fs::write(directory.join("graphql-introspection.json"), serde_json::to_vec(&graphql)?)?;
    records.push(timing("graphql_capacity_root_operations", || {
        let operations = graphql_root_operations(&graphql).map_err(anyhow::Error::msg)?;
        ensure!(operations.len() == 512 && operations[511].label == "query / field511");
        Ok(())
    })?);
    graphql["data"]["__schema"]["types"][0]["fields"].as_array_mut().unwrap().push(
        json!({"name":"overflow", "args":[], "type":{"kind":"SCALAR","name":"String"}}));
    ensure!(graphql_root_operations(&graphql).is_err());
    // Failed inspection/import must not mutate a previously admitted descriptor.
    ensure!(service.inspect(&schema.descriptors)? == schema);
    let mut log = format!("grpc_methods={} source_bytes={} descriptor_bytes={} field_guide_limit=256 graphql_root_fields=512\n",
        schema.methods.len(), input.content.len(), schema.descriptors.len());
    for record in records {
        log.push_str(&format!("RUSTMAN_PERF {record}\n"));
    }
    log.push_str("Offline public-port measurements only; no request, listener, workspace edit or native frame claim.\n");
    fs::write(directory.join("capacity.log"), log)?;
    println!("PASS schema capacity: {}", directory.display());
    Ok(())
}
