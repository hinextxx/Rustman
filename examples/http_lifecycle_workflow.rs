//! Finite real-adapter/script/storage acceptance, not a unit-test substitute.
use anyhow::{Result, ensure};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{ExecutionId, RequestId, request::*},
    environment::DynamicValues,
    http_execution::{HttpCompletion, HttpExecutionRequest, HttpOutcome, execute_http_request, response_warning},
    preparation::PreparationOptions,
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

#[cfg(unix)]
#[path = "support/script_worker_lifecycle.rs"]
mod script_worker_lifecycle;

async fn execute(
    id: RequestId,
    definition: RequestDefinition,
    scripts: Arc<ScriptWorkerClient>,
    cancellation: CancellationToken,
) -> HttpCompletion {
    execute_http_request(
        HttpExecutionRequest {
            request_id: id,
            execution_id: ExecutionId::new(),
            definition,
            environment: None,
            dynamic: DynamicValues {
                now: String::new(), timestamp: String::new(),
                uuid_v4: String::new(), uuid_v7: String::new(),
            },
            script_executor: scripts,
            preparation_options: PreparationOptions::default(),
            cancellation,
        },
        &TokioArtifactReader,
        &CookieHttpTransport(Default::default()),
    ).await
}

fn definition(url: String, before: Option<&str>, after: Option<&str>, timeout_ms: u32) -> RequestDefinition {
    RequestDefinition::new("Lifecycle acceptance", ProtocolDefinition::Http(HttpDefinition {
        url,
        scripts: Scripts { before: before.map(str::to_owned), after: after.map(str::to_owned) },
        policy: RequestPolicy { timeout_ms, ..Default::default() },
        ..Default::default()
    }))
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("http-lifecycle-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug");
    let scripts = Arc::new(ScriptWorkerClient::new(target.join("rustman-script-worker")));
    let mut cases = Vec::new();
    for (name, status, before, after, expected) in [
        ("success", "200 OK", Some("console.log('before');"), Some("console.log('after');"), "completed"),
        ("http-error-and-assertion", "503 Service Unavailable", None, Some("pw.test('expected failure', () => pw.expect(1).toBe(2));"), "warning"),
        ("pre-script-failure", "200 OK", Some("throw new Error('pre marker');"), None, "pre"),
        ("post-script-failure", "200 OK", None, Some("throw new Error('post marker');"), "post"),
    ] {
        let server = LocalHttpServer::spawn(1, move |_, _| LocalHttpResponse::new(status,
            &[("Content-Type", "text/plain")], b"retained\r\n")).await;
        let result = execute(RequestId::new(), definition(server.url("/case"), before, after, 3000), scripts.clone(), CancellationToken::new()).await;
        server.abort();
        let warning = response_warning(result.response.status_code.as_deref(),
            result.response.test_results.iter().filter(|test| !test.passed).count());
        match expected {
            "completed" => {
                ensure!(matches!(result.outcome, HttpOutcome::Completed) && warning.is_none());
                ensure!(result.response.body == "retained\r\n");
                ensure!(result.response.pre_request_console.as_deref().is_some_and(|s| s.contains("before")));
                ensure!(result.response.post_request_console.as_deref().is_some_and(|s| s.contains("after")));
            }
            "warning" => {
                ensure!(matches!(result.outcome, HttpOutcome::Completed));
                let warning = warning.ok_or_else(|| anyhow::anyhow!("HTTP/assertion warning missing"))?;
                ensure!(warning.contains("503") && warning.contains("1 script assertion"));
                ensure!(result.response.body == "retained\r\n");
            }
            "pre" => {
                ensure!(result.outcome.message().contains("PRE-REQUEST SCRIPT ERROR"));
                ensure!(result.response.attempt.is_none(), "pre-script failure must not admit HTTP");
            }
            "post" => {
                ensure!(result.outcome.message().contains("POST-REQUEST SCRIPT ERROR"));
                ensure!(result.response.status_code.as_deref().is_some_and(|s| s.starts_with("200")));
                ensure!(result.response.body == "retained\r\n", "script failure retains the received response");
            }
            _ => unreachable!(),
        }
        cases.push(name);
    }
    let invalid = execute(RequestId::new(), definition("not a URL".into(), None, None, 3000), scripts.clone(), CancellationToken::new()).await;
    ensure!(matches!(invalid.outcome, HttpOutcome::Failed(_)) && invalid.response.attempt.is_none());
    cases.push("invalid-input-no-admission");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let refused = format!("http://{}/refused", listener.local_addr()?);
    drop(listener);
    let result = execute(RequestId::new(), definition(refused, None, None, 3000), scripts.clone(), CancellationToken::new()).await;
    ensure!(matches!(result.outcome, HttpOutcome::Failed(_)));
    cases.push("connection-refused");

    let server = LocalHttpServer::spawn(1, |_, _| LocalHttpResponse::json("{}").delay(Duration::from_secs(2))).await;
    let result = execute(RequestId::new(), definition(server.url("/timeout"), None, None, 100), scripts.clone(), CancellationToken::new()).await;
    server.abort();
    ensure!(matches!(result.outcome, HttpOutcome::TimedOut));
    cases.push("transport-timeout");

    let (sent, mut received) = tokio::sync::mpsc::channel(1);
    let server = LocalHttpServer::spawn(1, move |_, _| {
        let _ = sent.try_send(());
        LocalHttpResponse::json("{}").delay(Duration::from_secs(2))
    }).await;
    let cancel = CancellationToken::new();
    let job = tokio::spawn(execute(RequestId::new(), definition(server.url("/cancel"), None, None, 3000), scripts.clone(), cancel.clone()));
    received.recv().await.ok_or_else(|| anyhow::anyhow!("No admitted cancellation request"))?;
    cancel.cancel();
    let result = job.await?;
    server.abort();
    ensure!(matches!(result.outcome, HttpOutcome::Canceled));
    cases.push("cancel-admitted-request");

    let storage = TursoStorageClient::create_new(&target.join("rustman-storaged"), &root.join("workspace.db"), StorageLimits::default()).await?;
    let stored = async {
        let mut workspace = DesktopWorkspace::create(Arc::new(storage.clone()), "Lifecycle acceptance".into()).await?;
        let (sent, mut received) = tokio::sync::mpsc::channel(1);
        let server = LocalHttpServer::spawn(1, move |_, request| {
            let _ = sent.try_send(request.to_vec());
            LocalHttpResponse::json("{\"from\":\"frozen\"}").delay(Duration::from_millis(300))
        }).await;
        let id = workspace.create_definition(definition(server.url("/frozen"), None, None, 3000)).await?;
        workspace.save_request(id, None).await?;
        let captured = workspace.opened_request(id)?;
        let job = tokio::spawn(execute(id, captured.definition.clone(), scripts, CancellationToken::new()));
        let wire = received.recv().await.ok_or_else(|| anyhow::anyhow!("No frozen execution"))?;
        ensure!(wire.starts_with(b"GET /frozen "));
        let edited = definition(server.url("/newer-unsent"), Some("throw new Error('save must not execute');"), None, 3000);
        workspace.edit_request(id, captured.edit_revision, edited.clone()).await?;
        let other = workspace.create_http_request().await?;
        let result = job.await?;
        server.abort();
        ensure!(result.request_id == id && matches!(result.outcome, HttpOutcome::Completed));
        ensure!(workspace.opened_request(id)?.definition == edited);
        ensure!(workspace.navigation_projection().await?.desktop.value.active_request == Some(other));
        workspace.save_request(id, None).await?;
        ensure!(!workspace.opened_request(id)?.is_dirty, "Save persists scripts without execution");
        Ok::<_, anyhow::Error>(())
    }.await;
    storage.close().await;
    stored?;
    cases.push("frozen-attempt-newer-edit-independent-selection-save");
    #[cfg(unix)]
    script_worker_lifecycle::qualify(&root).await?;
    std::fs::write(root.join("evidence.json"), serde_json::to_vec_pretty(&serde_json::json!({"cases": cases, "scope": "Internal HTTP/script/storage integration; not native GUI or external peer qualification"}))?)?;
    println!("PASS HTTP lifecycle: {}", root.display());
    Ok(())
}
