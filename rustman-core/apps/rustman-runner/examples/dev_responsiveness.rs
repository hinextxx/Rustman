//! Standalone default-dev storage measurements; not native rendering latency.
use rustman_application::desktop_workspace::DesktopWorkspace;
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::time::Instant;
use std::{path::PathBuf, sync::Arc};

fn emit(name: &str, samples: Vec<u64>) {
    println!(
        "RUSTMAN_PERF {}",
        serde_json::json!({"workload":name,"unit":"us","samples":samples})
    );
}
fn process_sample(stage: &str) {
    let pid = std::process::id().to_string();
    let rss = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok()?.trim().parse::<u64>().ok());
    let children = std::process::Command::new("pgrep")
        .args(["-P", &pid])
        .output()
        .ok()
        .filter(|o| matches!(o.status.code(), Some(0 | 1)))
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().count());
    println!(
        "RUSTMAN_PERF {}",
        serde_json::json!({"stage":stage,"rss_kib":rss,"child_processes":children})
    );
}

#[tokio::main]
async fn main() {
    let worker = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").expect("shared target"))
        .join("debug/rustman-storaged");
    let root =
        PathBuf::from(std::env::var_os("RUSTMAN_PERF_EVIDENCE").expect("evidence directory"));
    let database = root.join("performance.db");
    assert!(
        !database.exists(),
        "Measurement requires a fresh isolated database"
    );
    process_sample("before_storage");
    let mut startups = Vec::new();
    for _ in 0..31 {
        let started = Instant::now();
        let owner = TursoStorageClient::connect(&worker, &database, StorageLimits::default())
            .await
            .unwrap();
        startups.push(started.elapsed().as_micros() as u64);
        owner.close().await;
    }
    emit("storage_first_process_ready", vec![startups.remove(0)]);
    emit("storage_warm_process_ready", startups);
    process_sample("after_31_acknowledged_storage_closes");
    let owner = TursoStorageClient::connect(&worker, &database, StorageLimits::default())
        .await
        .unwrap();
    let mut workspace = DesktopWorkspace::create(Arc::new(owner.clone()), "Performance".into())
        .await
        .unwrap();
    let id = workspace.workspace_id();
    let mut bundle: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../docs/examples/ci-workflow.json"
    )))
    .unwrap();
    let template = bundle["data"]["requests"][0].clone();
    bundle["data"]["requests"] = (0..100)
        .map(|i| {
            let mut r = template.clone();
            r["definition"]["name"] = format!("Measured request {i:03}").into();
            r
        })
        .collect();
    bundle["profiles"][0]["requests"] = (0..100).map(serde_json::Value::from).collect();
    let (import, _) = workspace
        .preview_workflow_import(
            &bundle.to_string(),
            rustman_application::exchange::ConflictPolicy::Reject,
            None,
        )
        .await
        .unwrap();
    workspace.import_collections(import).await.unwrap();
    let requests = workspace
        .projection()
        .await
        .unwrap()
        .workspace
        .requests
        .iter()
        .take(8)
        .map(|r| r.saved.request_id)
        .collect::<Vec<_>>();
    for request in &requests {
        workspace.open_request(*request).await.unwrap();
    }
    let mut open = Vec::new();
    let mut projection = Vec::new();
    let mut tabs = Vec::new();
    for i in 0..31 {
        let start = Instant::now();
        let reopened = DesktopWorkspace::load(id, Arc::new(owner.clone()))
            .await
            .unwrap();
        open.push(start.elapsed().as_micros() as u64);
        let start = Instant::now();
        assert_eq!(
            reopened
                .projection()
                .await
                .unwrap()
                .workspace
                .requests
                .len(),
            100
        );
        projection.push(start.elapsed().as_micros() as u64);
        let start = Instant::now();
        workspace
            .activate_request(requests[i % requests.len()])
            .await
            .unwrap();
        tabs.push(start.elapsed().as_micros() as u64);
    }
    emit(
        "workspace_first_open_100_requests_8_tabs",
        vec![open.remove(0)],
    );
    emit("workspace_warm_open_100_requests_8_tabs", open);
    emit("workspace_projection_100_requests", projection);
    emit("saved_request_tab_activation_8_tabs", tabs);
    process_sample("after_populated_workspace_workload");
    drop(workspace);
    owner.close().await;
    process_sample("after_populated_workspace_close");
}
